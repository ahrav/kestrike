//! Each shard's `Cell` contains a `World` that holds the shard's media, records, reservation table and history.
//! The cells share one store double, one shard-route table and the round counter `Fleet::round`.
//!
//! `Fleet::play` draws a topology inside [`bounds::LIMITS`], seeds each shard's records from the single-shard
//! fixtures, and recovers every owner once from its capturing tenure's media. Each owner then, in a drawn order,
//! drops without quiesce and recovers while the other shards serve the GETs drawn for the [`DOWN_ROUNDS`] rounds
//! the shard stays down. Each recovered tenure reads every object in its shard during the retained-set sweep.
//! The reconciler stand-ins survey after each recovery. Every fresh activation and every restart, the one that
//! follows a standby's refused takeover included, is an incarnation of the production owner process (`owners`): one
//! `host::incarnation::begin`, its `Starting` status, its role read and its sequence through a fencer over the
//! host's device double, and the production bring-up, one `host::serve::turn_up` per owner turn of the round loop;
//! a bring-up whose turn ends short of `Live` goes through `host::incarnation::settle`, its one cold fallback and
//! its release, and one whose setup is refused ahead of its first turn is the cell's blocker and reaches no
//! `settle`, a limit `Fleet::rise` states with what it leaves unshown. Each host holds one supervisor core a
//! volume (`supervised`): every incarnation of an owner process takes
//! its start from that core, and each status the fleet builds for the process carries the run the start gave. A
//! standby's takeover in a host scenario (`hosts`) runs
//! one view period of the standby branch of `begin` (`owners::stand_by`, `host::incarnation::standby`), whose
//! `host::stand_by` takes over through a fencer over the standby's device double, and its
//! tenure starts through the same production bring-up (`Fleet::rise`). The `actors` module holds the owner turn and
//! the reconciler tick.
//!
//! A host scenario (`hosts`) instead boots every owner, has each acknowledge one FILL and one INVALIDATE, and runs
//! host actors that detect each other and take a lost owner's shards over; a reconciler scenario (`reconcile`) adds
//! reconciler actors that repair standbys over the zone's census.
//!
//! `Fleet::report` fills [`Verdicts`]: `one_owner` checks one owner per attempt and per activated tenure,
//! `keeps_volume` that no record, receipt or flip request moves the volume, `retained` RETAINED-OR-REFUSED over
//! each sweep and `World::judged` and, for a history that passes both, each published cut against the entries live
//! at its walk (`oracles::OFF_WALK`), `settles` the [`SETTLE_ROUNDS`] bound of a restart run and fleet oracle F5 over
//! `reconcile::REPAIR_SETTLE_ROUNDS` in a reconciler scenario, `within_share` HOST-SHARE over each host's seeded
//! roles, or in a reconciler scenario over the shape's static roles bound and each host's round-sampled peak of roles,
//! `untouched` the shards that serve through another shard's recovery, whose only store requests are their own
//! duties' record views, one record view of each deposed tenure of the shard and, in a host scenario, their
//! standby's wait, at most two record reads and no write a view period, and `census` fleet oracle F4 in a reconciler
//! scenario.
//! A run on the `az` or the `large` layout also fills `fenced` from `oracles::fenced_before_admission`: each tenure's
//! fence commits precede its first admitted operation.
//!
//! Every placement, recovery order and neighbour GET is a recorded decision, and so is the order of two reconcilers in
//! a round; the zone loop ranks its own candidate hosts. A replay refuses a decision whose candidates differ. Each
//! round of a host scenario from the hosts' start on also records its runnable actors, the running hosts, the tenures
//! that step and the running reconcilers, or one idle candidate when none runs, as one forced decision
//! (`draws::ACTORS`), so a replay whose round holds another set of them is refused before that round steps; the order
//! of those actors within a round is fixed and not recorded. The boot rounds before the hosts start record no such
//! decision: the configuration, the recorded placements and the recorded boot order fix which tenures step in them. The
//! owner processes a host runs beside its serving tenures are outside that decision: the waits a round steps and every
//! owner process the host loop (`Fleet::run_hosts`) runs between rounds. Each follows its own source: a named standby's
//! wait the shard record, an unnamed host's wait the volume record's unenrolled attach, a park's wait the parking exit
//! that ended its restart or its tenure, a queued takeover an agent's nomination, a restart its host's return, its
//! volume's cleared stall or its volume's failure (`Fleet::fail_volume`), a rerun the exit that named it or, for a
//! process that holds, the script's rerun of the hold (`Fleet::rerun_held`) or, under the fleet's rerun arm, the
//! hold itself (`Fleet::held_rerun_rounds`), and a fresh activation the flip that made
//! its replacement volume active and, while it stays due, each retry (`Fleet::fresh_dues`). None of them is a
//! candidate, so the decision by itself refuses no difference in them. A replay that differs in one is refused where
//! the difference reaches a recorded decision: a returning host's restart is a choice among the queued ones at
//! `draws::NEXT` (`Fleet::next_return`), the loss a failed volume opens draws its GETs (`Fleet::open_loss`), and a
//! tenure a takeover, a restart, a rerun or a fresh activation raises is one of the decision's tenures from the next
//! round on. A difference that reaches no recorded decision shows in the report alone, in the parts that hold these
//! processes: each shard's record history, activations and blockers, each volume's record history, the wait periods'
//! read and write counts and the wait exits, the host log, and the volume, zone, degraded and reconciler logs.
//!
//! Once `Live`, every tenure runs the production serving duties, built as a deployed owner's are, with a capture
//! policy and a roll cap (`Fleet::duties_of`): each owner turn of a fleet round is one `host::incarnation::turn`,
//! the owner's poll and then `host::Duties::turn`,
//! over an inline store lane (`host::Lane::inline`) whose client reaches the store through the cell's own
//! fault actor (`duty_actor`) inside its holder host's outages (`HostOut`), and whose control plane lists the attachments
//! the fleet publishes each round (`plane`): a record view every `DUTY_VIEW_US`, an attachment listing every five views,
//! the owner's drop of the ended pairs its reclaim returns, the
//! tenure open's Confirm and suffix reservation, suffix steps and the coverage write of each held INVALIDATE. A
//! tenure that attached cold publishes a checkpoint at its open, and a tenure whose capture start finds no free
//! checkpoint slot rolls: its
//! duties end `Rerun(Planned)` and its process restarts the shard in place. The
//! workload helpers that wait for a FILL, an INVALIDATE's acknowledgement or the duties' open step the tenure's owner
//! and duties inside one fleet round while the other actors wait. Each turn also reads the tenure's recovery line once
//! its first-safe-hit span closes, as `serve` writes it. The exit the duties or the owner's state names ends the
//! duties. From that turn the served check (`serves`) counts the tenure out, its owner keeps its slot of the live
//! table and is polled each round until the fleet ends the tenure, and an exit its scenario does not script fails the
//! run's credit. In a host scenario an exit that names a rerun or reads `Deposed` ends the shard's tenure as `serve`
//! does, through `serve::teardown`, whose drain runs the tenure's device rounds and ends with one more sample of the
//! device for the ownership monitor, once the tenure's host runs. A deposed tenure that withdrew in a slot past the
//! cells ends the same way. After a rerun exit the process's next incarnation, its role read and `host::recover`, runs
//! once every open loss has sent its drawn GETs and its host is not paused, and the host loop ends once every such
//! tenure on a running host is torn down and every queued rerun whose host is not paused has had its turn. A crash of
//! the host drops its queued reruns, counted as dropped; its return restarts the shards it held. A paused host's
//! teardown and rerun wait for the host's resume; a run that ends with the host still paused closes its ended tenure
//! uncounted and counts each rerun still queued (`HostLog::rerun_pending`). A queued rerun that a later ended tenure of
//! the same cell replaces fails the run (`HostLog::rerun_displaced`). A restart run, which has
//! no hosts, runs no teardown and no next incarnation. A hold is the exit of a bring-up or a recovery, which ends
//! before its tenure serves.
//!
//! Each tenure serves under the `Honest` clock and the moving bounds from the fleet's round, so a live owner
//! renews its Report window every round it is stepped. The write guard stays unarmed in every run. A restart run
//! issues GETs alone. In a host scenario each boot tenure, and each tenure a zone's return restarts, also publishes
//! one FILL and acknowledges one INVALIDATE after its sweep.

use std::collections::{BTreeSet, VecDeque};
use std::num::NonZeroU32;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::failover::evidence::Pair;
use crate::failover::records::{self, Host, Record, RecordedPair, ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{self as restart_tests, Stored};
use crate::failover::retire::Target;
use crate::failover::route::HighWater;
use crate::failover::serving::State;
use crate::failover::takeover::tests::{
    bound_record, fence_page_zero_of, holder_on, holds_registered, lineage_on,
};
use crate::oracle::{NEVER_SERVED, Preserved, Tenure};
use crate::storage::device::sim::Capture;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Item, Key, Outcome, Store, Write};
use crate::storage::warm_sim::{layout, object_key, share_of, storage_shared, tenure_a_on};
use crate::storage::{EngineBudget, HostShare, MetadataOutcome, Readiness};

use super::super::ShardRoutes;
use super::super::client::{GetRefused, SessionState};
use super::super::fetch::{Decider, Outcome as Fetched};
use super::super::requests::RequestId;
use super::cycles::{Plant as CyclePlant, Verdict, hex};
use super::deposed_commands::slot_units_read;
use super::stale_owner::removal;
use super::{
    FleetDuties, GetEnd, GetRecord, Grounds, Inline, Pools, ROUND_US, Serving, Source, WINDOW,
    World, accepted_by, activate, closed, commands_step, content, first, honest, release_clock,
    sample_overflow, tenure_of,
};

pub(crate) mod actors;
pub(crate) mod alarms;
pub(crate) mod bounds;
#[allow(
    dead_code,
    reason = "the simulation worker's scheduled cases call the catalog"
)]
pub(crate) mod catalog;
#[allow(
    dead_code,
    reason = "the simulation worker's scheduled case runs the fault rounds"
)]
pub(crate) mod cycles;
pub(crate) mod degraded;
pub(crate) mod draws;
pub(crate) mod ended;
pub(crate) mod faults;
pub(crate) mod handoff;
pub(crate) mod handoff_deadline;
pub(crate) mod handoff_faults;
pub(crate) mod held_attach;
pub(crate) mod hosts;
pub(crate) mod lost;
pub(crate) mod oracles;
pub(crate) mod owners;
pub(crate) mod plane;
pub(crate) mod reconcile;
pub(crate) mod restarting;
pub(crate) mod roster;
pub(crate) mod successive;
pub(crate) mod supervised;
pub(crate) mod topology;
pub(crate) mod volumes;
pub(crate) mod waves;
pub(crate) mod zones;

#[cfg(test)]
mod alarm_tests;
#[cfg(test)]
mod count_outage_tests;
#[cfg(test)]
mod cut_standby_tests;
#[cfg(test)]
mod degraded_tests;
#[cfg(test)]
mod detector_count_tests;
#[cfg(test)]
mod driven;
#[cfg(test)]
mod ended_tests;
#[cfg(test)]
mod exit_end_loss_tests;
#[cfg(test)]
mod fallback_tests;
#[cfg(test)]
mod handoff_deadline_tests;
#[cfg(test)]
mod handoff_tests;
#[cfg(test)]
mod handoff_wave_tests;
#[cfg(test)]
mod held_attach_tests;
#[cfg(test)]
mod hold_tests;
#[cfg(test)]
mod host_tests;
#[cfg(test)]
mod inside_repair_tests;
#[cfg(test)]
mod kept_shard_tests;
#[cfg(test)]
mod lost_owner_tests;
#[cfg(test)]
mod lost_tests;
#[cfg(test)]
mod open_write_tests;
#[cfg(test)]
mod own_build_tests;
#[cfg(test)]
mod owner_tests;
#[cfg(test)]
mod park_tests;
#[cfg(test)]
mod planned_handoff_tests;
#[cfg(test)]
mod queue_tests;
#[cfg(test)]
mod reaches_tests;
#[cfg(test)]
mod read_fault_tests;
#[cfg(test)]
mod repair_tests;
#[cfg(test)]
mod rerun_tests;
#[cfg(test)]
mod restarting_tests;
#[cfg(test)]
mod returned_owner_tests;
#[cfg(test)]
mod serving_tests;
#[cfg(test)]
mod standby_quorum_tests;
#[cfg(test)]
mod stopped_tests;
#[cfg(test)]
mod successive_tests;
#[cfg(test)]
pub(super) mod tests;
#[cfg(test)]
mod two_host_loss_tests;
#[cfg(test)]
mod undelivered_transfer_tests;
#[cfg(test)]
mod unlisted_standby_tests;
#[cfg(test)]
mod volume_tests;
#[cfg(test)]
mod wave_tests;
#[cfg(test)]
mod zone_tests;

use self::draws::{Draws, Refusal, Tag};
use self::faults::{Faults, Hostile, Reach};
use self::hosts::{HostActor, HostLog, Loss, Scenario};
use self::oracles::{HostUse, Judged, Settle, Volumes, Watched};
use self::reconcile::{ReconLog, ReconcilerActor};
use self::topology::{Placement, Placing, Shape, Topology};

/// A crashed owner restarts after `DOWN_ROUNDS` rounds. During those rounds, the other shards serve the GETs drawn
/// for the recovery.
pub(crate) const DOWN_ROUNDS: u64 = 4;
/// `settles` bounds the rounds from an owner's crash until the recovered tenure has an active client session by
/// `SETTLE_ROUNDS`. The bound is a hypothesis.
pub(crate) const SETTLE_ROUNDS: u64 = 64;
/// The turns one wait for a GET's outcome, a bootstrap or a client session takes before the run stops `Stalled`.
const WAIT_ROUNDS: u32 = 8_000;
const FIRST_KEY_EPOCH: u64 = 16;
const FIRST_HOST_ID: u8 = 0x40;
pub(crate) const SHARE_BYTES: u64 = 1 << 22;
pub(crate) const BOOT_READ_BYTES: u64 = 4 * crate::storage::IO_UNIT as u64;
pub(crate) const TAKEOVER_READ_BYTES: u64 =
    BOOT_READ_BYTES + 2 * super::SUFFIX_STEP * crate::storage::IO_UNIT as u64;
/// [`Config::limited`] sets the host share to half the combined read bytes of two takeovers and one boot.
pub(crate) const LIMITED_SHARE_BYTES: u64 = (2 * TAKEOVER_READ_BYTES + BOOT_READ_BYTES) / 2;
const SHARE_INTERVAL_US: u64 = 10 * ROUND_US;
/// The tenure slots each host holds beyond its seeded roles when reconcilers run, for loads of shards it was
/// designated for during the run.
const REPAIR_SLOTS: usize = 6;
/// The rounds `serve::teardown` drains an ended tenure's owner before it gives up and keeps the owner.
const TEARDOWN_ROUNDS: u64 = 64;
/// When every GET still in flight at an exited tenure's cell is a watch GET, [`Fleet::tear_down_ended`] interrupts
/// them after this many rounds, counted from the first round a GET delays that teardown.
const EXIT_GET_ROUNDS: u64 = 8;
/// The static bound on a host's roles, owned shards and census entries together, in every fleet shape.
pub(crate) const ROLES_MAX: u32 = 6;

/// A deliberate defect of the world or the driver that one fleet check must detect, or that removes a check's
/// reach event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// `Fleet::plant_records` rewrites the shard's record with its standby as owner, no standby and `attempts`
    /// unchanged.
    TwinTenure,
    /// In a scenario whose reconcilers run, `Fleet::plant_loss` lists the shard's volume in state `error` on the zone
    /// double after its host is lost. In any other scenario `Fleet::plant_records` rewrites the shard's record at the
    /// next generation with `attempts` zero.
    LossEvidence,
    /// The shard's recovery after its crash calls `drop_from_ram` before its sweep.
    RestoredEntryMiss,
    /// In a restart run the crashed owner stays down while `Fleet::restart` reports no blocker; in a reconciler
    /// scenario `Fleet::collect` keeps the shard at the index from taking a blocker.
    SilentBlocker,
    /// `Fleet::share` calculates the shard owner's share using an owner count of one.
    WholeShare,
    /// During the shard's crash episode, the target shard of the first GET sent calls `drop_from_ram` on the
    /// requested object. In a host scenario the index names the lost host by member index, and the first GET of
    /// that host's loss is refused.
    NeighborRefusal,
    /// The schedule holds each owner's first recovery alone, so the run ends before any crash. The plant applies
    /// to the whole run and ignores the profile's index.
    NoCrashEpisode,
    /// The shard's recovery after its crash leaves its `sweep` at `None`.
    SkippedSweep,
    /// A host scenario records a second activation of the shard's successor tenure, on a host other than the
    /// successor and the seeded owner, under an authority `ServingAuthority::fixture_under` builds at the
    /// successor's session.
    TwinStart,
    /// The host at the index, by member index in a restart run as in a host scenario, is charged twice its share
    /// and one byte more of device reads on each load, reads its storage never charged.
    UnchargedRead,
    /// Every recovery charge of the run fits its share window: storage's limiter bypass (`recovery::io_share`'s
    /// `IGNORE`, every charge fits) is armed on the run's thread. The plant applies to the whole run and ignores the
    /// profile's index. It changes a run from the first charge the bypass admits above its room.
    IgnoredShare,
    /// A second loop under the census cap plus one runs beside the first. The plant applies to the whole run and
    /// ignores the profile's index.
    WideCap,
    /// `Fleet::plant_survey` removes the enrollment steps of the shard at the index from each survey.
    DropNeed,
    /// `Fleet::collect` enters `CensusFull` for the shard at the index with no refusal behind it.
    UnbackedBlocker,
    /// `Fleet::drop_entry` removes the shard's census entry at the index while its record still names the standby.
    UncoveredEntry,
    /// The host that takes the shard over starts its fencer's device before the standby's view period runs, so the
    /// device call precedes the takeover's compare-and-swap, and the period's CAS-BEFORE-DEVICE assertion over the
    /// record the fencer's connect met panics.
    EarlyDevice,
    EnrollBack,
    /// The log of the first admitted operation of the first returning tenure of the shard at the index reads zero
    /// commits on every coverage page, so the operation precedes the tenure's fence commits.
    EarlyAdmission,
    /// Once the fixpoint count of a reconciler scenario has started, `Fleet::plant_settled_write` rewrites zone 1's
    /// census with the value it holds through loop 0's store, one store write of a settled zone. The plant ignores
    /// the profile's index.
    SettledWrite,
    /// Once the fixpoint count of a reconciler scenario has started, every reconciler actor drops its loop and stays
    /// down for the rest of the run. The plant ignores the profile's index.
    LoopsDown,
    /// Once the fixpoint count of a reconciler scenario has started, `Fleet::plant_settled_call` sends one create
    /// request through loop 0's effects while zone 1's control plane reads down, one mutating call of a settled zone.
    /// The plant ignores the profile's index.
    SettledCall,
    /// While a crash cell's designation aim stands, `Fleet::plant_aimed_rewrite` rewrites the aimed shard's record at
    /// its version with the value it holds, through loop 0's store. The plant ignores the profile's index.
    AimedRewrite,
    /// Before the actuation that holds the exhausted-attach case's planned `Detach` of H1 from s2,
    /// `Fleet::plant_detach_unlisted` sends the zone double a detach request of H1's instance from s2's volume, which
    /// the double logs and which drops the instance from the volume's listing. The plant ignores the profile's index.
    DetachUnlisted,
    /// Once a survey of the exhausted-attach case plans the `End` of H1 from s2, `Fleet::plant_ended_elsewhere` ends
    /// H1's live entry on s2's volume in place before that survey's actuation, a write of no loop. In
    /// [`Scenario::ZonePaused`] it ends the first leftover entry that a survey of the open outage's zone plans to
    /// end, in the same place. The plant ignores the profile's index.
    EndedElsewhere,
    /// Once a loss or a crash episode is open, the serving duties' store of the untouched shard at the index reads its
    /// shard record once more, beside its record views.
    ExtraRead,
    /// Once a loss or a crash episode is open, the serving duties' store of the untouched shard at the index rewrites
    /// its shard record at its version with the value it holds.
    DutyRewrite,
    /// The run's coverage writes acknowledge a held INVALIDATE on a write whose reply is unknown
    /// (`coverage::ACK_ON_UNKNOWN`). The plant ignores the profile's index. The report reads it planted once a
    /// coverage write of a tenure's duties reached the store and got an unknown reply; a write a holder host's
    /// outage answers unknown ([`HostOut`]) reaches no store and is not counted.
    AckOnUnknown,
    /// Each view period while waiting, the standby of the shard the index names supplements its role read with one
    /// read of a shard record ([`standby_extra_index`]): its own, or another shard's that the index also names.
    StandbyExtraRead,
    /// The standby process of the shard at the index publishes no `Standby` status from its wait, so its host's agent
    /// addresses it no witness.
    WaitUnpublished,
    /// In a host scenario every tenure of the host at the index publishes flat device and completion counters with
    /// one command pending, while the host stays healthy: the flat-progress gray owner.
    FlatProgress,
    /// The host agents send each nomination once, at its publication, and re-send no kept nomination
    /// (`host::agent`'s `published-only` mutant of NAMED-STANDBY). The plant ignores the profile's index.
    EmitOnce,
    /// The host agents' health rule reads a held or silent process unhealthy whether or not its shard names a
    /// standby elsewhere (`host::agent`'s `any-hold` mutant of the host health rule). The plant ignores the
    /// profile's index.
    UnhealthyOnAnyHold,
    /// The restart of the shard at the index records, in the activation log the one-owner check reads, an
    /// activation at the tenure its role read named, the tenure the record held ahead of the restart's bump: the
    /// activation-from-the-role-read mutant of NoEpochReuse at the driver's log. It appends the entry once the
    /// incarnation returned and starts no session.
    RoleReadActivation,
    /// Each view period of the standby wait of the shard at the index starts its fencer's device before the period
    /// runs: the mutant of the exit and phase table whose waiting phase holds a device.
    WaitDevice,
    /// The standby wait of the shard at the index stops once the shard record names its host owner, so a planned
    /// handoff's target reads no restart role and starts no incarnation.
    TargetUnwaited,
    /// The parked process of the shard at the index publishes a `Held` status with a volume entry while it parks.
    ParkedPublishes,
    /// The ended-target handoff of the shard at the index leaves every agent's restart grace at
    /// `RESTART_GRACE_US`, so the parked target's host reads healthy for the whole run.
    UnscaledGrace,
    /// A returning restart of the shard at the index reads its pre-read record with another host named owner while
    /// its incarnation acquires a tenure, so `Fleet::restart_by`'s deposed-owner guard drops the tenure; the zone
    /// log then names a deposed host that acquired a tenure, which DEPOSED_SERVED fails.
    ForeignPreRead,
    /// The restart of the shard at the index whose incarnation ended with a parking exit issues one extended Report
    /// through its host's device double before it parks, and each park of that shard, a retired serving tenure's
    /// included, issues one in its first view period. Each Report marks the run planted.
    ParkedCommand,
    /// The parked process of the shard at the index publishes a `Withdrawn` status with no volume entry while it
    /// parks, at each turn of its host's agent, one a round.
    ParkedWithdraws,
    /// The first read through `Fleet::volume_now` of the volume record of the shard at the index that holds a pair
    /// returns to its caller, and logs, the record without its last pair, as a read of a write that never committed
    /// would. The caller is the step of the driver or the read of the report that reads the cell first. A host or
    /// reconciler scenario whose run takes such a read fails it by `UNCOMMITTED_PAIRS`. A run that takes none leaves
    /// `Report::planted` false and reads `Unrun` as every hostile run does: the host loss runs no reconciler and reads
    /// a cell's record only in its report, where the shard record names a standby, so planted at a shard its standby
    /// took over it alters no read. A restart run's report takes the read and the plant alters it, and the run's
    /// credit, which judges no logged read, reads `Unrun` too.
    UncommittedPairs,
    /// `Fleet::held` keeps no hold of the shard at the index for an incarnation whose `Exit::Held` carries no
    /// refusal, so that process publishes no `Held` entry and no recovery slot, and `Fleet::rerun_held` never runs its
    /// next incarnation.
    UnrefusedHold,
    /// The zone loop's QUORUM-PREMISE counts hosts that read `Lost` among a standby's possible probers
    /// (`zone_loop::plan::LOST_PROBERS_COUNTED`) for the whole run, so its status names no `quorum-unreachable`
    /// blocker for a lost owner whose standby cannot gather a quorum. The plant counts as planted for the whole run of
    /// a fleet that runs a reconciler; a fleet that runs none runs no zone loop, so nothing reads the control and the
    /// plant changes nothing.
    LostProbersCounted,
    /// The held process of the shard at the index publishes its `Held` entry with no recovery attempt, so no row that
    /// reads the entry's recovery fires for it.
    HeldNoRecovery,
    /// The injector's loss of the volume of the shard at the index leaves the zone double listing that volume in use
    /// and healthy, so the zone loop judges it healthy.
    LostListedHealthy,
    /// The altered report of the host at the index ([`faults::Action::ForgeReport`]) never reaches its zone loop,
    /// which keeps the host's earlier report.
    ForgeUndelivered,
    /// The zone double lists no foreign attachment of the volume of the shard at the index
    /// ([`faults::Action::AttachForeign`]).
    ForeignUnlisted,
    /// The record view of the shard at the index reads its shard record under the store's own namespace where
    /// [`Scenario::RecordNamespace`](hosts::Scenario::RecordNamespace) aims another.
    NamespaceUnserved,
    /// The scenario's script carries no aimed read ([`faults::Action::ReconcilerRead`]) of the cell at the index, so
    /// the loop reads the shard record as the store holds it. A run with no reconciler plants nothing.
    ReconcilerReadUnaimed,
    /// The serving duties of every tenure of the shard at the index run with no control plane, so their polls carry
    /// no listing, read `Unobserved`, and the owner's reclaim selects no ended pair to drop.
    Unlisted,
    /// While a zone's control plane is down, its double takes `degraded::STORM` more instance listings each tick of
    /// its loop. The plant ignores the profile's index.
    ListingStorm,
    /// Inside reconciler 0's store window, loop 0's store reads its census `degraded::STORM` more times each tick.
    /// In a restart, takeover or successive cell, each owner-process incarnation inside its host's store window reads
    /// its shard record `degraded::STORM` more times through its own reach. The plant ignores the profile's index.
    RequestStorm,
    /// In the first recovery window after reconciler 0's store window heals, loop 0's store reads its census
    /// `degraded::STORM` more times each tick. In a restart, takeover or successive cell, each owner-process
    /// incarnation in the first recovery window of its host's store window reads its shard record `degraded::STORM`
    /// more times through its own reach. The plant ignores the profile's index.
    HealBurst,
    /// Every store outage, store latency, unknown-reply and control-plane outage episode loses its heal, so the fault
    /// lasts to the end of the run. The plant ignores the profile's index.
    Unhealed,
    /// Each GET of the serving phase that the shard at the index serves inside its store window makes its serving
    /// duties' store read the shard record once.
    HitRead,
    /// In the first recovery window after the store window of the serving duties of the shard at the index heals,
    /// their store reads the shard record `degraded::STORM` more times.
    OwnerBurst,
    /// Each GET of the serving phase that the shard at the index serves inside its store window reads the shard
    /// record once through the shared store, past every actor's reach.
    HitDirect,
    /// At the firing of the serving duties' store window, the duties of the shard at the index take
    /// `degraded::STORM` write arms that pass, ahead of the window's own arm.
    AckUnknown,
    /// While a zone's control plane is down, its loop's effect boundary takes one attach call on each tick the loop
    /// actuates. The plant ignores the profile's index.
    OutageCall,
    /// After each owner-process incarnation, a restart or a takeover, of a restart, takeover or successive cell that
    /// ended refused or unread, the volume's reservation table logs one more Report; under store latency, the
    /// bring-up of the tenure an incarnation returned starts at once. The plant ignores the profile's index.
    DeviceAhead,
    /// In a successive cell where s2 activates the tenure of the first write above its boot attempt, once that
    /// write committed and its tenure activated, the store commits the competing write of the other host through
    /// its `DoubleWin` arm (`Fleet::successive_round`). In a stopped-successor cell that first write is the stopped
    /// takeover's, whose tenure s2 never activates, so the plant commits nothing there and the run stops stalled at
    /// the host loop's settle. The plant ignores the profile's index.
    DoubleWinner,
    /// In the isolated-owner cell, each deposed tenure's device completes the commands of its FILL and INVALIDATE
    /// after its successor's preempt with no Reservation Conflict. The plant ignores the profile's index.
    StaleDeviceEffect,
    /// In the isolated-owner cell, the volume's reservation table takes each deposed tenure's registration back as
    /// holder before the tenure's FILL and INVALIDATE, as a preempt that kept it would. The plant ignores the profile's
    /// index.
    SkippedPreempt,
    /// In a stopped-successor cell, the fleet records an activation of the tenure the stopped takeover would have
    /// returned, on the successor's host. The plant ignores the profile's index.
    InterruptedActivation,
    /// The zone loops' deploy gates skip the APART rule of `failover::rollout::room` (the gate's own both-in-flight
    /// plant). The plant ignores the profile's index.
    BothInFlight,
    /// The wave's request sink answers `Delivered` and hands no request to a tenure. The plant ignores the profile's
    /// index.
    RequestDropped,
    /// The sink drops every request as under `RequestDropped`, and the gates grade every admitted action healthy with
    /// full evidence (the gate's own unrestarted-healthy plant). The plant ignores the profile's index.
    UnrestartedHealthy,
    /// The zone loops' deploy gates skip the standby check of every shard a candidate owns (the gate's own
    /// standby-unchecked plant). The plant ignores the profile's index.
    StandbyUnchecked,
    /// The zone loops' deploy gates latch no halt for a refused or held restart (the gate's own refusal-unread
    /// plant). The plant ignores the profile's index.
    RefusalUnread,
    /// The handoff fault cells arm no fault: the request is handed and the handoff runs unfaulted. The plant ignores
    /// the profile's index.
    FaultUnarmed,
    /// The zone loops' deploy gates read a color done once each shard of its hosts holds basic evidence (the gate's
    /// own color-on-basic plant). The plant ignores the profile's index.
    ColorOnBasic,
    /// The zone loops' deploy gates let a release's canary free its next action on basic evidence (the gate's own
    /// canary-on-basic plant). The plant ignores the profile's index.
    CanaryOnBasic,
    /// The zone loops' deploy gates read every color after a release's first done, whatever the shards of its hosts
    /// hold (the gate's own later-color-done plant). The plant ignores the profile's index.
    LaterColorDone,
    /// The zone loops' deploy gates grade an admitted action healthy with full evidence once the shard record names
    /// its serving host owner above the admitted attempt count, the host's report unread (the gate's own
    /// healthy-at-bump plant). The plant ignores the profile's index.
    HealthyAtBump,
    /// In a restart cell, the fleet drops each rerun that an incarnation of the restarting host's process queued
    /// (`Fleet::rerun_refused`), as a supervisor that starts no next incarnation would. The plant ignores the
    /// profile's index.
    DroppedRerun,
    /// In the takeover cell whose compare-and-swap did not commit, the successor's host drops each witness for the
    /// taken shard once its takeover refused `TakeOver`, as an agent that keeps no nomination would, and the
    /// waiting standby takes nothing over. The plant ignores the profile's index.
    DroppedNomination,
    /// In the deposed-stale-view cell, before each deposed tenure's INVALIDATE, the harness writes each of the
    /// shard's coverage pages back with the fence the page held before the successor's fence, as a takeover whose
    /// fence writes never reached the store would leave them (`Fleet::drop_fence`). The plant ignores the profile's
    /// index.
    DroppedFence,
    /// When a zone's outage opens, the first down cell's volume record ends its owner's live entry. The plant ignores
    /// the profile's index.
    RoleEnd,
    /// When a zone's outage opens, the first down cell's volume record drops its first recorded pair. The plant
    /// ignores the profile's index.
    DownPairDrop,
    /// While a zone's outage is open, its loop's effect boundary takes one detach request for the first down cell's
    /// owner. The plant ignores the profile's index.
    DownDetach,
    /// The serving duties are built with no control plane ([`Plant::Unlisted`] over every cell). The zone-paused
    /// case's pair-drop controls run it. The plant ignores the profile's index.
    ListingWithheld,
    /// Once a zone has returned ([`ZoneLog::returned`](zones::ZoneLog::returned)), every survey is actuated without
    /// its `Detach` steps. The zone-paused case's detach control runs it. The plant ignores the profile's index.
    DetachWithheld,
    /// When a zone's outage opens, the plant ends one leftover live entry of a down cell's volume record with one
    /// exact-version write, ahead of every tick of the zone's loop. The plant ignores the profile's index.
    LeftoverEnd,
    /// When a zone's outage closes, the plant drops one leftover entry's pair with one exact-version write, ahead of
    /// every poll of a returning owner. The plant ignores the profile's index.
    ReturnPairDrop,
    /// A window of device errors is in force and the device double fails no command. The plant ignores the profile's
    /// index.
    ErrorsWithheld,
    /// In [`Scenario::Cycles`], a restart that ends with no tenure after its bump moved the shard record, a bump
    /// whose reply is unknown and that committed, leaves the zone's hosts on the record they read before it: no host
    /// reads the moved record until another write the host loop makes. The plant ignores the profile's index.
    UnreadBump,
    /// In [`Scenario::EarlierFormat`], the cell's volume holds this build's format with both roots' version fields
    /// damaged, in place of an earlier build's whole root: the root pair shows no other format, so no retirement is
    /// requested.
    DamagedRoot,
    /// The host at the index, by member index, samples its recovery I/O above its limit, a reading the report codec
    /// does not carry, on each turn until its report writer has refused one due report over it
    /// (`SealError::Field`). The host's next turn seals the report.
    SampleOverLimit,
    /// Once the shard at the index carries `VolumeImpaired` or `CorrelatedHold`, `Fleet::plant_kept_blocker` writes
    /// that blocker and its state over the shard's row of each later survey that names another or none and removes
    /// the shard's steps from that survey's plan: a loop that never clears a volume-side blocker and repairs
    /// nothing under it.
    BlockerKept,
    /// In [`Scenario::SupervisedKill`], the supervisor of the killed owner of the cell at the index leaves the
    /// hand-over of the final status open across the next start: the successor publishes its `Starting` status
    /// ahead of the hand-over's first publish try, which the supervisor makes at its host agent's next turn.
    EarlyStart,
    /// In [`Scenario::SupervisedKill`], each rerun of the owner process of the cell at the index publishes as its
    /// predecessor did, with the incarnation the core gave the run ahead of it.
    ReusedIncarnation,
    /// `Fleet::rise` withholds the renewal handle at the start of each tenure of the single-reach shard at the index.
    RenewalWithheld,
    UnprovedMove,
}

impl Plant {
    pub(crate) const ALL: [Self; 93] = [
        Self::TwinTenure,
        Self::LossEvidence,
        Self::RestoredEntryMiss,
        Self::SilentBlocker,
        Self::WholeShare,
        Self::NeighborRefusal,
        Self::NoCrashEpisode,
        Self::SkippedSweep,
        Self::TwinStart,
        Self::UnchargedRead,
        Self::IgnoredShare,
        Self::WideCap,
        Self::DropNeed,
        Self::UnbackedBlocker,
        Self::UncoveredEntry,
        Self::EarlyDevice,
        Self::EnrollBack,
        Self::EarlyAdmission,
        Self::SettledWrite,
        Self::LoopsDown,
        Self::SettledCall,
        Self::AimedRewrite,
        Self::DetachUnlisted,
        Self::EndedElsewhere,
        Self::ExtraRead,
        Self::DutyRewrite,
        Self::AckOnUnknown,
        Self::StandbyExtraRead,
        Self::WaitUnpublished,
        Self::FlatProgress,
        Self::EmitOnce,
        Self::UnhealthyOnAnyHold,
        Self::RoleReadActivation,
        Self::WaitDevice,
        Self::TargetUnwaited,
        Self::ParkedPublishes,
        Self::UnscaledGrace,
        Self::ForeignPreRead,
        Self::ParkedCommand,
        Self::ParkedWithdraws,
        Self::UncommittedPairs,
        Self::UnrefusedHold,
        Self::LostProbersCounted,
        Self::HeldNoRecovery,
        Self::LostListedHealthy,
        Self::ForgeUndelivered,
        Self::ForeignUnlisted,
        Self::NamespaceUnserved,
        Self::ReconcilerReadUnaimed,
        Self::Unlisted,
        Self::ListingStorm,
        Self::RequestStorm,
        Self::HealBurst,
        Self::Unhealed,
        Self::HitRead,
        Self::OwnerBurst,
        Self::HitDirect,
        Self::AckUnknown,
        Self::OutageCall,
        Self::DeviceAhead,
        Self::DoubleWinner,
        Self::StaleDeviceEffect,
        Self::SkippedPreempt,
        Self::InterruptedActivation,
        Self::BothInFlight,
        Self::RequestDropped,
        Self::UnrestartedHealthy,
        Self::StandbyUnchecked,
        Self::RefusalUnread,
        Self::FaultUnarmed,
        Self::ColorOnBasic,
        Self::CanaryOnBasic,
        Self::LaterColorDone,
        Self::HealthyAtBump,
        Self::DroppedRerun,
        Self::DroppedNomination,
        Self::DroppedFence,
        Self::RoleEnd,
        Self::DownPairDrop,
        Self::DownDetach,
        Self::ListingWithheld,
        Self::DetachWithheld,
        Self::LeftoverEnd,
        Self::ReturnPairDrop,
        Self::ErrorsWithheld,
        Self::UnreadBump,
        Self::DamagedRoot,
        Self::SampleOverLimit,
        Self::BlockerKept,
        Self::EarlyStart,
        Self::ReusedIncarnation,
        Self::RenewalWithheld,
        Self::UnprovedMove,
    ];

    /// `Config::identity` encodes the hostile profile with the plant code.
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::RestoredEntryMiss => CyclePlant::RestoredEntryMiss.code(),
            Self::TwinTenure => 13,
            Self::LossEvidence => 14,
            Self::SilentBlocker => 15,
            Self::WholeShare => 16,
            Self::NeighborRefusal => 17,
            Self::NoCrashEpisode => 18,
            Self::SkippedSweep => 19,
            Self::TwinStart => 20,
            Self::UnchargedRead => 21,
            Self::IgnoredShare => 95,
            Self::WideCap => 22,
            Self::DropNeed => 23,
            Self::UnbackedBlocker => 24,
            Self::UncoveredEntry => 25,
            Self::EarlyDevice => 26,
            Self::EnrollBack => 40,
            Self::EarlyAdmission => 45,
            Self::SettledWrite => 50,
            Self::LoopsDown => 68,
            Self::SettledCall => 69,
            Self::AimedRewrite => 70,
            Self::DetachUnlisted => 71,
            Self::EndedElsewhere => 72,
            Self::ExtraRead => 51,
            Self::DutyRewrite => 52,
            Self::AckOnUnknown => 53,
            Self::StandbyExtraRead => 54,
            Self::WaitUnpublished => 55,
            Self::FlatProgress => 56,
            Self::EmitOnce => 57,
            Self::UnhealthyOnAnyHold => 58,
            Self::RoleReadActivation => 59,
            Self::WaitDevice => 41,
            Self::TargetUnwaited => 42,
            Self::ParkedPublishes => 43,
            Self::UnscaledGrace => 44,
            Self::ForeignPreRead => 96,
            Self::ParkedCommand => 119,
            Self::ParkedWithdraws => 118,
            Self::UncommittedPairs => 97,
            Self::UnrefusedHold => 98,
            Self::LostProbersCounted => 99,
            Self::HeldNoRecovery => 100,
            Self::LostListedHealthy => 101,
            Self::ForgeUndelivered => 102,
            Self::ForeignUnlisted => 103,
            Self::NamespaceUnserved => 104,
            Self::ReconcilerReadUnaimed => 110,
            Self::Unlisted => 105,
            Self::ListingStorm => 30,
            Self::RequestStorm => 31,
            Self::HealBurst => 32,
            Self::Unhealed => 33,
            Self::HitRead => 34,
            Self::OwnerBurst => 35,
            Self::HitDirect => 36,
            Self::AckUnknown => 37,
            Self::OutageCall => 38,
            Self::DeviceAhead => 39,
            Self::DoubleWinner => 46,
            Self::StaleDeviceEffect => 47,
            Self::SkippedPreempt => 48,
            Self::InterruptedActivation => 49,
            Self::BothInFlight => 60,
            Self::RequestDropped => 61,
            Self::UnrestartedHealthy => 62,
            Self::StandbyUnchecked => 63,
            Self::RefusalUnread => 64,
            Self::FaultUnarmed => 65,
            Self::ColorOnBasic => 66,
            Self::CanaryOnBasic => 67,
            Self::LaterColorDone => 73,
            Self::HealthyAtBump => 74,
            Self::DroppedRerun => 27,
            Self::DroppedNomination => 28,
            Self::DroppedFence => 29,
            Self::RoleEnd => 80,
            Self::DownPairDrop => 81,
            Self::DownDetach => 82,
            Self::ListingWithheld => 83,
            Self::DetachWithheld => 84,
            Self::LeftoverEnd => 85,
            Self::ReturnPairDrop => 86,
            Self::ErrorsWithheld => 87,
            Self::UnreadBump => 88,
            Self::DamagedRoot => 89,
            Self::SampleOverLimit => 106,
            Self::BlockerKept => 90,
            Self::EarlyStart => 107,
            Self::ReusedIncarnation => 108,
            Self::RenewalWithheld => 120,
            Self::UnprovedMove => 121,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    /// A run that passes earns credit.
    Legal,
    /// The plant and the zero-based index of the cell it applies to; shard numbers start at one. For
    /// `NeighborRefusal` the index names the crashed shard whose episode sends the refused GET, and in a host
    /// scenario the lost host by member index. For `WholeShare` in a host scenario, and for `UnchargedRead`,
    /// `FlatProgress`, `ForgeUndelivered` and `SampleOverLimit` in every scenario, the index names a host by member
    /// index. An index that names a host may lie past the last cell, on a layout with that many hosts: the `tiny`,
    /// `az` and `trio` layouts place more hosts than shards. For `StandbyExtraRead` the index packs the reading and
    /// the read cell ([`standby_extra_index`]). A plant whose variant doc says it ignores the index plants whatever
    /// the index is, and any other plant with an index past the last cell plants nothing. `Config::identity` encodes
    /// the index of every plant.
    Hostile(Plant, u32),
    /// A hostile profile whose episodes may break a premise of the fleet's rules; it plants nothing.
    Arm(Hostile),
}

/// One run's inputs. `Draws::record` derives every decision from `root`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) root: u64,
    pub(crate) shape: Shape,
    /// The GETs drawn for each crash episode, sent to the shards that serve through it.
    pub(crate) requests: u32,
    pub(crate) profile: Profile,
    pub(crate) scenario: Scenario,
    /// The kinds `Scenario::Cycles` draws; every other scenario draws none.
    pub(crate) drawn: cycles::Kinds,
}

impl Config {
    /// One zone of six hosts in three partitions and six shards of eight objects: each host owns one shard.
    pub(crate) fn six(root: u64) -> Self {
        let shape = Shape {
            zones: 1,
            partitions: 3,
            hosts: 6,
            shards: 6,
            objects: 8,
            reconcilers: 2,
            placing: Placing::Drawn,
            cap: 6,
            roles_max: ROLES_MAX,
            share_bytes: SHARE_BYTES,
        };
        Self {
            root,
            shape,
            requests: 2,
            profile: Profile::Legal,
            scenario: Scenario::Restarts,
            drawn: cycles::Kinds::DRAWN,
        }
    }

    pub(crate) fn reaches(root: u64) -> Self {
        Self {
            scenario: Scenario::Reaches,
            ..Self::six(root)
        }
    }

    /// Two zones of two hosts each and eight shards of four objects: each host holds four roles.
    pub(crate) fn dense(root: u64) -> Self {
        let shape = Shape {
            zones: 2,
            partitions: 2,
            hosts: 2,
            shards: 8,
            objects: 4,
            reconcilers: 2,
            placing: Placing::Drawn,
            cap: 4,
            roles_max: ROLES_MAX,
            share_bytes: SHARE_BYTES,
        };
        Self {
            shape,
            ..Self::six(root)
        }
    }

    /// The `small` layout of [`Placing::Small`] with eight objects per shard, under `Fleet::play`'s restarts.
    pub(crate) fn small(root: u64) -> Self {
        let shape = Shape {
            zones: 1,
            partitions: 4,
            hosts: 6,
            shards: 6,
            objects: 8,
            reconcilers: 2,
            placing: Placing::Small,
            cap: 6,
            roles_max: ROLES_MAX,
            share_bytes: SHARE_BYTES,
        };
        Self {
            shape,
            ..Self::six(root)
        }
    }

    /// The `trio` layout of [`Placing::Trio`] with eight objects per shard, under `Fleet::play`'s restarts.
    pub(crate) fn trio(root: u64) -> Self {
        let shape = Shape {
            hosts: 8,
            placing: Placing::Trio,
            ..Self::small(root).shape
        };
        Self {
            shape,
            ..Self::six(root)
        }
    }

    /// The `tiny` layout of [`Placing::Tiny`] with eight objects per shard and one reconciler.
    pub(crate) fn tiny(root: u64) -> Self {
        let shape = Shape {
            zones: 1,
            partitions: 3,
            hosts: 4,
            shards: 2,
            objects: 8,
            reconcilers: 1,
            placing: Placing::Tiny,
            cap: 2,
            roles_max: ROLES_MAX,
            share_bytes: SHARE_BYTES,
        };
        Self {
            shape,
            ..Self::six(root)
        }
    }

    /// The `az` layout of [`Placing::Az`] with eight objects per shard, one reconciler per zone and a census cap of
    /// six per zone, under `scenario`.
    pub(crate) fn az(root: u64, scenario: Scenario) -> Self {
        let shape = Shape {
            zones: 2,
            partitions: 4,
            hosts: 6,
            shards: 8,
            objects: 8,
            reconcilers: 1,
            placing: Placing::Az,
            cap: 6,
            roles_max: ROLES_MAX,
            share_bytes: SHARE_BYTES,
        };
        Self {
            shape,
            scenario,
            ..Self::six(root)
        }
    }

    /// The `large` layout of [`Placing::Large`] with 16 objects per shard, one reconciler per zone and a census cap of
    /// eight per zone, under the drawn fault rounds of [`Scenario::Cycles`].
    pub(crate) fn large(root: u64) -> Self {
        let shape = Shape {
            zones: 2,
            partitions: 4,
            hosts: 6,
            shards: 16,
            objects: 16,
            reconcilers: 1,
            placing: Placing::Large,
            cap: 8,
            roles_max: ROLES_MAX,
            share_bytes: SHARE_BYTES,
        };
        Self {
            shape,
            scenario: Scenario::Cycles,
            ..Self::six(root)
        }
    }

    /// `az` with no fault.
    pub(crate) fn az_settle(root: u64) -> Self {
        Self::az(root, Scenario::Settle)
    }

    /// `az` under a deploy wave with one host in flight per zone.
    pub(crate) fn wave(root: u64) -> Self {
        Self::az(root, Scenario::Wave { hosts: 1 })
    }

    /// `az` under a deploy wave with two hosts in flight per zone.
    pub(crate) fn wave_wide(root: u64) -> Self {
        Self::az(root, Scenario::Wave { hosts: 2 })
    }

    /// `az` under a deploy wave with one more event, which `case` names.
    pub(crate) fn wave_case(root: u64, case: hosts::WaveCase) -> Self {
        Self::az(root, Scenario::WaveCase(case))
    }

    /// `az` where every host of zone 1 stops and returns.
    pub(crate) fn zone_loss(root: u64) -> Self {
        Self::az(root, Scenario::ZoneLoss)
    }

    /// `az` where every host of zone 1 stops while the control plane reports the zone's volumes impaired.
    pub(crate) fn zone_impaired(root: u64) -> Self {
        Self::az(root, Scenario::ZoneImpaired)
    }

    /// `az` where H0 pauses and its standbys take its shards over, and every host of zone 1 then stops and returns.
    pub(crate) fn zone_paused(root: u64) -> Self {
        Self::az(root, Scenario::ZonePaused)
    }

    /// `az` where H3 crashes, H0 takes s3 over, and every host of zone 1 then stops and returns.
    pub(crate) fn zone_deposed(root: u64) -> Self {
        Self::az(root, Scenario::ZoneDeposed)
    }

    /// The run allocates this many tenure slots.
    pub(crate) fn slots(&self) -> u32 {
        if self.scenario == Scenario::Cycles {
            let members = self.shape.members() as usize;
            return (members * cycles::SLOTS_PER_HOST) as u32;
        }
        let members = self.shape.members();
        if self.scenario == Scenario::ZonePaused {
            return self
                .shape
                .shards
                .saturating_mul(4)
                .saturating_add(members * 3);
        }
        match self.scenario.hosted() && self.zoned() {
            true => self.shape.shards.saturating_mul(4).saturating_add(members),
            false => self.scenario.tenures(&self.shape),
        }
    }

    /// Whether the run holds two zones, in the `az` or the `large` layout, where the fleet judges the
    /// fence-before-admission check.
    pub(crate) fn zoned(&self) -> bool {
        self.shape.placing.zoned()
    }

    /// `small` with one reconciler actor under `scenario`.
    pub(crate) fn repair(root: u64, scenario: Scenario) -> Self {
        let mut config = Self {
            scenario,
            ..Self::small(root)
        };
        config.shape.reconcilers = 1;
        config
    }

    pub(crate) fn single_loss(root: u64, case: lost::Case) -> Self {
        Self::repair(root, Scenario::SingleLoss(case))
    }

    pub(crate) fn settle(root: u64) -> Self {
        Self::repair(root, Scenario::Settle)
    }

    /// The settle with H2's first report after the boot altered on its way to the zone loop ([`Scenario::Forged`]).
    pub(crate) fn forged(root: u64) -> Self {
        Self::repair(root, Scenario::Forged)
    }

    pub(crate) fn reenroll(root: u64) -> Self {
        Self::repair(root, Scenario::Reenroll)
    }

    pub(crate) fn slot_moved(root: u64) -> Self {
        Self::repair(root, Scenario::SlotMoved)
    }

    /// The operator's flip across the loop's attach record of a standby ([`Scenario::StandbyAcrossFlip`]).
    pub(crate) fn standby_across_flip(root: u64) -> Self {
        Self::repair(root, Scenario::StandbyAcrossFlip)
    }

    pub(crate) fn standby_loss(root: u64) -> Self {
        Self::repair(root, Scenario::StandbyLoss)
    }

    pub(crate) fn standby_silent(root: u64) -> Self {
        Self::repair(root, Scenario::StandbySilent)
    }

    pub(crate) fn held_ring(root: u64) -> Self {
        Self::repair(root, Scenario::HeldRing)
    }

    pub(crate) fn double_loss(root: u64) -> Self {
        Self::repair(root, Scenario::DoubleLoss)
    }

    pub(crate) fn quorum_loss(root: u64) -> Self {
        Self::repair(root, Scenario::QuorumLoss)
    }

    /// The two-host loss of [`Config::partition_loss`] with the reconciler running.
    pub(crate) fn partition_repair(root: u64) -> Self {
        Self::repair(root, Scenario::PartitionRepair)
    }

    /// The three-host loss of [`Config::partition_loss_at`] with one reconciler running, on `trio`.
    pub(crate) fn partition_repair_at(root: u64) -> Self {
        let mut config = Self::repair(root, Scenario::PartitionRepairAt);
        config.shape = Shape {
            reconcilers: 1,
            ..Self::trio(root).shape
        };
        config
    }

    /// `small` with a census cap of five, where s5 starts with no standby.
    pub(crate) fn census_full(root: u64) -> Self {
        let mut config = Self::repair(root, Scenario::CensusFull);
        config.shape.cap = 5;
        config
    }

    /// `small` with a census cap of five, where s5 starts with no standby and no fault follows.
    pub(crate) fn past_target(root: u64) -> Self {
        let mut config = Self::repair(root, Scenario::PastTarget);
        config.shape.cap = 5;
        config
    }

    /// `small` where s2's volume holds a third attach, of H1; H0 and H5 crash and H1 survives.
    pub(crate) fn attach_survivor(root: u64) -> Self {
        Self::repair(root, Scenario::AttachSurvivor)
    }

    /// `small` where s2's volume holds a third attach, of H1; H0, H1 and H5 crash.
    pub(crate) fn attach_closed(root: u64) -> Self {
        Self::repair(root, Scenario::AttachClosed)
    }

    pub(crate) fn foreign(root: u64) -> Self {
        Self::repair(root, Scenario::Foreign).arm(Hostile::ForeignRegistrant)
    }

    /// The reconciler's read of s0's record under another namespace ([`Scenario::ReconcilerNamespace`]), or at its
    /// version before the last ([`Scenario::ReconcilerRegressed`]), under the store-kill profile.
    pub(crate) fn reconciler_read(root: u64, namespace: bool) -> Self {
        let scenario = match namespace {
            true => Scenario::ReconcilerNamespace,
            false => Scenario::ReconcilerRegressed,
        };
        Self::repair(root, scenario).arm(Hostile::StoreKill)
    }

    /// The foreign attachment of s0's volume ([`Scenario::ForeignAttach`]).
    pub(crate) fn foreign_attach(root: u64) -> Self {
        Self::repair(root, Scenario::ForeignAttach)
    }

    /// s3's volume of an earlier build's format, attached warm when `warm` and cold otherwise
    /// ([`Scenario::EarlierFormat`]).
    pub(crate) fn earlier_format(root: u64, warm: bool) -> Self {
        Self::repair(root, Scenario::EarlierFormat { warm })
    }

    /// The host loss of `small` under two reconciler actors.
    pub(crate) fn racing(root: u64) -> Self {
        let mut config = Self::repair(root, Scenario::Racing);
        config.shape.reconcilers = 2;
        config
    }

    pub(crate) fn crash(root: u64, cell: reconcile::CrashCell) -> Self {
        let scenario = Scenario::Crash(cell);
        match cell.fresh {
            true => Self::repair(root, scenario),
            false => Self {
                scenario,
                ..Self::tiny(root)
            },
        }
    }

    pub(crate) fn handoff(root: u64) -> Self {
        Self::repair(root, Scenario::Handoff)
    }

    pub(crate) fn handoff_ended(root: u64) -> Self {
        Self::repair(root, Scenario::HandoffEnded)
    }

    /// `small` under the planned handoff ([`Scenario::PlannedHandoff`]).
    pub(crate) fn planned_handoff(root: u64) -> Self {
        Self::repair(root, Scenario::PlannedHandoff)
    }

    pub(crate) fn handoff_wave(root: u64, round: u8) -> Self {
        Self::repair(root, Scenario::HandoffWave { round })
    }

    /// `small` under the planned handoff with its target's attach ended inside the transfer
    /// ([`Scenario::PlannedHandoffEnded`]).
    pub(crate) fn planned_handoff_ended(root: u64) -> Self {
        Self::repair(root, Scenario::PlannedHandoffEnded)
    }

    /// `small` under the planned handoff with the fault cell `fault` ([`Scenario::HandoffFault`]).
    pub(crate) fn handoff_fault(root: u64, fault: handoff_faults::HandoffFault) -> Self {
        Self::repair(root, Scenario::HandoffFault(fault))
    }

    pub(crate) fn impaired(root: u64) -> Self {
        Self::repair(root, Scenario::Impaired)
    }

    /// `small` where H5 crashes, zone 1's control plane then goes down, and H0 crashes inside the outage.
    pub(crate) fn plane_outage(root: u64) -> Self {
        Self::repair(root, Scenario::PlaneOutage)
    }

    /// `small` where the reconciler's store requests fail while H5, standby of s2 and s4, crashes.
    pub(crate) fn store_outage(root: u64) -> Self {
        Self::repair(root, Scenario::StoreOutage)
    }

    /// `small` where each store request of the reconciler is charged `degraded::LATENCY_ROUNDS` rounds while H5
    /// crashes.
    pub(crate) fn store_latency(root: u64) -> Self {
        Self::repair(root, Scenario::StoreLatency)
    }

    /// In `small`, H5 crashes and the loop attaches H2 as s2's replacement standby. H2's store requests fail.
    /// The outage runs from H2's attach record for `degraded::STUCK_ROUNDS` rounds.
    pub(crate) fn enroll_outage(root: u64) -> Self {
        Self::repair(root, Scenario::EnrollOutage)
    }

    /// `small` where the store requests of every tenure's serving duties fail while each shard serves its serving
    /// phase.
    pub(crate) fn serving_outage(root: u64) -> Self {
        Self {
            scenario: Scenario::ServingOutage,
            ..Self::small(root)
        }
    }

    /// `small` where each store request of every tenure's serving duties is charged `degraded::LATENCY_ROUNDS` rounds
    /// while each shard serves its serving phase.
    pub(crate) fn serving_latency(root: u64) -> Self {
        Self {
            scenario: Scenario::ServingLatency,
            ..Self::small(root)
        }
    }

    /// `small` where each write of every tenure's serving duties times out with its commit while each shard serves its
    /// serving phase.
    pub(crate) fn serving_unknown(root: u64) -> Self {
        Self {
            scenario: Scenario::ServingUnknown,
            ..Self::small(root)
        }
    }

    /// Successive owners of s2's retained volume, as `cell` scripts them, on `small`; the third-host cell runs one
    /// reconciler.
    pub(crate) fn successive(root: u64, cell: successive::Cell) -> Self {
        let scenario = Scenario::Successive(cell);
        match cell.repairs() {
            true => Self::repair(root, scenario),
            false => Self {
                scenario,
                ..Self::small(root)
            },
        }
    }

    pub(crate) fn takeover(root: u64, cell: restarting::Takeover) -> Self {
        Self {
            scenario: Scenario::Takeover(cell),
            ..Self::small(root)
        }
    }

    pub(crate) fn cold_fallback(root: u64, damaged: bool) -> Self {
        Self::fallback(
            root,
            match damaged {
                true => hosts::Fallback::Damaged,
                false => hosts::Fallback::Intact,
            },
        )
    }

    pub(crate) fn fallback(root: u64, cell: hosts::Fallback) -> Self {
        Self {
            scenario: Scenario::ColdFallback(cell),
            ..Self::small(root)
        }
    }

    /// H3 restarts its shard under the store fault `cell` selects. Kill cells use the `StoreKill` profile.
    pub(crate) fn restart(root: u64, cell: restarting::Cell) -> Self {
        let config = Self {
            scenario: Scenario::Restart(cell),
            ..Self::small(root)
        };
        match cell.arm() {
            Some(_) => config.arm(faults::Hostile::StoreKill),
            None => config,
        }
    }

    pub(crate) fn impaired_brief(root: u64) -> Self {
        Self::repair(root, Scenario::ImpairedBrief)
    }

    pub(crate) fn impaired_reread(root: u64) -> Self {
        Self::repair(root, Scenario::ImpairedReread)
    }

    pub(crate) fn stall(root: u64) -> Self {
        Self::repair(root, Scenario::Stall)
    }

    pub(crate) fn shared_stall(root: u64) -> Self {
        Self::repair(root, Scenario::SharedStall)
    }

    pub(crate) fn lost_alone(root: u64) -> Self {
        Self::repair(root, Scenario::LostAlone)
    }

    pub(crate) fn correlated(root: u64) -> Self {
        Self::repair(root, Scenario::Correlated)
    }

    /// `small` where s3's volume is lost alone and s4's volume turns impaired before the create step.
    pub(crate) fn correlated_late(root: u64) -> Self {
        Self::repair(root, Scenario::CorrelatedLate)
    }

    /// `tiny` with no fault and its one reconciler running.
    pub(crate) fn tiny_settle(root: u64) -> Self {
        Self {
            scenario: Scenario::Settle,
            ..Self::tiny(root)
        }
    }

    pub(crate) fn replace(root: u64, cell: volumes::ReplaceCell) -> Self {
        Self {
            scenario: Scenario::Replace(cell),
            ..Self::tiny(root)
        }
    }

    pub(crate) fn deposed_candidate(root: u64) -> Self {
        let mut config = Self {
            scenario: Scenario::DeposedCandidate,
            ..Self::tiny(root)
        };
        config.shape.roles_max = 1;
        config
    }

    /// H0's loss on `small`, with the store timeout of `cell` on one write of s4's boot tenure's serving duties.
    pub(crate) fn store_unknown(root: u64, cell: hosts::Unknown) -> Self {
        Self {
            scenario: Scenario::StoreUnknown(cell),
            ..Self::small(root)
        }
    }

    /// H0's loss on `small`, with s4's boot coverage write timed out and committed and the page's re-read returning
    /// the page's first version, under the store-kill profile: the read serves a version below one already
    /// committed, which a correct store never does.
    pub(crate) fn page_regressed(root: u64) -> Self {
        Self {
            scenario: Scenario::PageRegressed,
            ..Self::small(root)
        }
        .arm(faults::Hostile::StoreKill)
    }

    /// H0's loss on `small`, with the record view of s4's acknowledged boot tenure reading its shard record under
    /// another namespace ([`Scenario::RecordNamespace`]), under the store-kill profile.
    pub(crate) fn record_namespace(root: u64) -> Self {
        Self {
            scenario: Scenario::RecordNamespace,
            ..Self::small(root)
        }
        .arm(faults::Hostile::StoreKill)
    }

    /// H0's loss on `small`, with the record view of s4's acknowledged boot tenure reading its shard record's version
    /// before the last, under the store-kill profile.
    pub(crate) fn record_regressed(root: u64) -> Self {
        Self {
            scenario: Scenario::RecordRegressed,
            ..Self::small(root)
        }
        .arm(faults::Hostile::StoreKill)
    }

    /// H3's crash and return on `small`, with its restart's bump of s3 timed out and not committed
    /// ([`Scenario::UnknownBump`]).
    pub(crate) fn unknown_bump(root: u64) -> Self {
        Self {
            scenario: Scenario::UnknownBump,
            ..Self::small(root)
        }
    }

    pub(crate) fn host_loss(root: u64) -> Self {
        Self {
            scenario: Scenario::HostLoss,
            ..Self::small(root)
        }
    }

    /// Each host receives [`LIMITED_SHARE_BYTES`] per share interval.
    /// H3 takes over s0 and s1 and boots s3, so each of its three owners receives a third of that share.
    /// Storage's attach refuses a part below an owner's largest recovery bulk charge plus the reserve (`AttachError::RecoveryLimits`).
    pub(crate) fn limited(root: u64) -> Self {
        let mut config = Self::host_loss(root);
        config.shape.share_bytes = LIMITED_SHARE_BYTES;
        config
    }

    /// `small`'s two-host partition loss ([`Scenario::PartitionLoss`]), below the host agent's self-suspicion
    /// threshold.
    pub(crate) fn partition_loss(root: u64) -> Self {
        Self {
            scenario: Scenario::PartitionLoss,
            ..Self::small(root)
        }
    }

    /// The loss of `trio`'s three-host first partition ([`Scenario::PartitionLossAt`]), at the host agent's
    /// self-suspicion threshold.
    pub(crate) fn partition_loss_at(root: u64) -> Self {
        Self {
            scenario: Scenario::PartitionLossAt,
            ..Self::trio(root)
        }
    }

    pub(crate) fn owner_pause(root: u64) -> Self {
        Self {
            scenario: Scenario::OwnerPause,
            ..Self::small(root)
        }
    }

    /// `small` where the owner process of H0's first cell, the shard a report prints as shard 1, is killed once
    /// H0's tenures acknowledged, and its supervisor starts
    /// the next incarnation on H0. The layout's two reconcilers run. The scenario's credit does not require its
    /// settle verdict to pass; a settle verdict that fails fails the run, apart from the unsettled rule in a run
    /// whose prober premise failed ([`Report::failures`]).
    pub(crate) fn supervised_kill(root: u64) -> Self {
        Self {
            scenario: Scenario::SupervisedKill,
            ..Self::small(root)
        }
    }

    pub(crate) fn owner_isolation(root: u64) -> Self {
        Self {
            scenario: Scenario::OwnerIsolation,
            ..Self::small(root)
        }
    }

    pub(crate) fn false_suspicion(root: u64) -> Self {
        Self {
            scenario: Scenario::FalseSuspicion,
            ..Self::small(root)
        }
    }

    pub(crate) fn arm(self, hostile: Hostile) -> Self {
        Self {
            profile: Profile::Arm(hostile),
            ..self
        }
    }

    #[cfg(test)]
    pub(crate) fn arm_legal(self) -> Self {
        Self {
            profile: Profile::Legal,
            ..self
        }
    }

    pub(crate) fn hostile(self, plant: Plant, at: u32) -> Self {
        Self {
            profile: Profile::Hostile(plant, at),
            ..self
        }
    }

    /// The first sixteen hex digits of the SHA-256 of the [`IDENTITY_TAG`] tag followed by a fixed-width encoding of
    /// every field. [`replay`] refuses a recording that carries another identity. The tag stands for the encoding and
    /// for the run's fixed behavior: the fixtures, the schedule of one boot and one crash per shard, each host
    /// scenario's script, the reconciler actor's steps, the `DOWN_ROUNDS`, `REPAIR_SLOTS`, `reconcile::RESTART_ROUNDS`,
    /// `reconcile::REPAIR_SETTLE_ROUNDS` and share constants, the draw sites and the report's lines. A change to
    /// any of them takes a new tag. The report's lines the tag stands for are those a record holds and those of a run
    /// with no plant armed: a pinned digest, a cataloged scenario digest, a scheduled line, and every line of a report
    /// under `Profile::Legal` or `Profile::Arm`. The report of a run under a plant (`Profile::Hostile`) that no such
    /// record holds says by its `planted` field whether the plant changed the run. A slot-moved run is the exception:
    /// its field reads true from the slot's move on, whether or not the plant was made ([`Report::planted`]). A change
    /// that moves lines of those reports alone keeps the tag: a recording of such a run made ahead of the change
    /// carries the same identity. It replays to the moved report where the run takes the recorded decisions, and stops
    /// by [`Stopped::Choice`] where the run's decisions leave the tape. The catalog's line of a run (`catalog::line`)
    /// is no line of its report: it names the verdicts the run's scenario judges out of a report that holds them
    /// all, and a change that moves that line over an equal report keeps the tag.
    pub(crate) fn identity(&self) -> String {
        self.identity_tagged(IDENTITY_TAG)
    }

    /// The identity of [`Config::identity`] over `tag`.
    fn identity_tagged(&self, tag: &[u8]) -> String {
        let Self {
            root,
            shape:
                Shape {
                    zones,
                    partitions,
                    hosts,
                    shards,
                    objects,
                    reconcilers,
                    placing,
                    cap,
                    roles_max,
                    share_bytes,
                },
            requests,
            profile,
            scenario,
            drawn,
        } = *self;
        let mut bytes = tag.to_vec();
        bytes.extend(root.to_le_bytes());
        bytes.extend(zones.to_le_bytes());
        bytes.extend(partitions.to_le_bytes());
        bytes.extend(hosts.to_le_bytes());
        bytes.extend(shards.to_le_bytes());
        bytes.extend([objects, reconcilers, placing.code()]);
        bytes.extend(cap.to_le_bytes());
        bytes.extend(roles_max.to_le_bytes());
        bytes.extend(share_bytes.to_le_bytes());
        bytes.extend(requests.to_le_bytes());
        bytes.extend(scenario.code());
        bytes.extend(drawn.bits().to_le_bytes());
        match profile {
            Profile::Legal => bytes.push(0),
            Profile::Hostile(plant, at) => {
                bytes.extend([1, plant.code()]);
                bytes.extend(at.to_le_bytes());
            }
            Profile::Arm(hostile) => bytes.extend([2, hostile.code()]),
        }
        hex(&Sha256::digest(&bytes)[..8])
    }

    fn planted(&self, plant: Plant) -> bool {
        matches!(self.profile, Profile::Hostile(of, _) if of == plant)
    }

    fn admits(&self) -> Result<(), bounds::Refused> {
        let mut started = self.shape;
        let wide = self.scenario.repairs() && self.planted(Plant::WideCap);
        started.reconcilers = started.reconcilers.saturating_add(u8::from(wide));
        self.scenario.admits(&started)
    }

    fn planted_at(&self, plant: Plant, at: usize) -> bool {
        self.profile == Profile::Hostile(plant, at as u32)
    }

    /// The scenario's episodes the run plays, and whether [`Plant::ReconcilerReadUnaimed`] removed from them an aimed
    /// reconciler read of the cell the index names. Under [`Plant::NoCrashEpisode`] or [`Plant::FaultUnarmed`] the
    /// script lacks the loss episodes [`Scenario::episodes`] leaves out of a planted run, and the flag is false.
    fn script(&self) -> (Vec<faults::Episode>, bool) {
        let planted = self.planted(Plant::NoCrashEpisode) || self.planted(Plant::FaultUnarmed);
        let mut episodes = self.scenario.episodes(planted);
        let before = episodes.len();
        episodes.retain(|episode| {
            !matches!(episode.action, faults::Action::ReconcilerRead { at, .. }
                if self.planted_at(Plant::ReconcilerReadUnaimed, at))
        });
        let unaimed = episodes.len() < before;
        (episodes, unaimed)
    }

    /// Under [`Plant::StandbyExtraRead`], the cell whose shard record the standby of cell `at` reads once more in each
    /// view period of its wait, as the profile's index names it ([`standby_extra_index`]); `None` for any other cell
    /// or profile.
    fn standby_extra_read(&self, at: usize) -> Option<usize> {
        let Profile::Hostile(Plant::StandbyExtraRead, index) = self.profile else {
            return None;
        };
        let reader = (index & 0xFFFF) as usize;
        (reader == at).then(|| match index >> 16 {
            0 => at,
            read => read as usize - 1,
        })
    }
}

/// The profile index of [`Plant::StandbyExtraRead`] under which the standby of cell `reader` reads the shard record of
/// cell `read` once more in each view period: `reader` in the low 16 bits and one more than `read` above them, so the
/// identity, which encodes the index, names both cells. An index below 65,536 names the reader's own record.
pub(crate) fn standby_extra_index(reader: usize, read: usize) -> u32 {
    let low = u32::try_from(reader).expect("a cell index below 65,536");
    let high = u32::try_from(read + 1).expect("a cell index below 65,535");
    assert!(low <= 0xFFFF && high <= 0xFFFF, "cell indices below 65,535");
    low | (high << 16)
}

/// The object whose INVALIDATE each boot tenure acknowledges in the workload (`Fleet::workload`): its first
/// checkpoint object.
pub(crate) const BOOT_INVALIDATE: u8 = 1;

/// The format tag [`Config::identity`] hashes first.
pub(crate) const IDENTITY_TAG: &[u8] =
    b"fleet-v130-a-view-period-steps-the-target-of-a-handoff-that-waits-beside-the-standby-the-record-names-and-a-shard-s-report-names-the-units-of-each-recovery-s-reads-behind-a-write-that-covers-them";

/// One tenure that started, loaded from the source it carried and opened its client session: warm from the
/// checkpoint its shard record named, or cold where the record named none, as on a replacement volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Recovered {
    pub(crate) tenure: Tenure,
    pub(crate) host: Host,
    /// Whether the recovery follows the owner's process crash; the owner's first recovery of the run does not.
    pub(crate) after_crash: bool,
    /// The interval runs from recovery start until the client session becomes active. After a crash, the
    /// interval starts at the crash.
    pub(crate) rounds: u64,
    /// The objects the sweep counted eligible and how many of them it received with exact bytes. The sweep sends a
    /// GET of every object of the shard's world.
    /// A cold sweep after a checkpoint drop can count an object the cold tenure served.
    pub(crate) sweep: Option<(u32, u32)>,
    pub(crate) share: HostShare,
    pub(crate) peak_bytes: u64,
    /// `read_bytes` counts the bytes of the load's reads that the device double accepted since the attach.
    pub(crate) read_bytes: u64,
    /// `pass_bytes` counts the bytes of the capture pass's read-backs that the device double accepted since the
    /// attach: each read of a range that one earlier write of the same attach covers whole.
    pub(crate) pass_bytes: u64,
    /// The share windows in which the owner's recovery limiter refused a charge (`io_saturated_windows`).
    pub(crate) saturated: u64,
}

/// The GETs drawn for a shard while another shard recovered, and those it served with exact bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Neighbour {
    pub(crate) offered: u32,
    pub(crate) served: u32,
}

/// The reconciler stand-ins' ticks, and the shard records they read that name no standby, summed over the ticks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Reconciled {
    pub(crate) ticks: u32,
    pub(crate) unnamed: u32,
}

pub(crate) type Activation = (crate::net::ownership::Shard, Tenure, Host, BringUp);

/// `Fleet::brought_up` records the tenure's bring-up outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BringUp {
    Rising,
    Crashed,
    Deposed,
    Fenced,
    Refused,
    Unlabeled,
    Unread,
    Opened,
    Served,
}

impl BringUp {
    fn owes_a_sweep(self) -> bool {
        !matches!(
            self,
            Self::Crashed | Self::Deposed | Self::Fenced | Self::Unlabeled | Self::Unread
        )
    }
}

/// The units that the reads of one recovery touched from its attach to the start of its sweep ([`device_reads`]): the
/// units of the checkpoint slots that the load's reads touched, and each device unit of its read-backs, in the order
/// of the reads. `None` stands for a capture that overflowed: it can lack a read, so it tells no units.
pub(crate) type SlotReads = Option<(BTreeSet<u32>, Vec<u32>)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShardReport {
    pub(crate) placement: Placement,
    pub(crate) owner: Host,
    pub(crate) standby: Host,
    pub(crate) recoveries: Vec<Recovered>,
    /// What the reads of each of `recoveries` touched, in their order, by the tenure's device double's own capture.
    pub(crate) slot_reads: Vec<SlotReads>,
    pub(crate) blockers: Vec<String>,
    pub(crate) attempts: u32,
    pub(crate) neighbour: Neighbour,
    /// The object each GET offered to the shard during another shard's recovery named, in send order.
    pub(crate) requested: Vec<u8>,
    /// The objects whose INVALIDATE a tenure of the shard acknowledged, and those whose unacknowledged one took effect
    /// when its tenure closed ([`Cell::settle_held`], [`Cell::settle_removed`]).
    pub(crate) invalidated: BTreeSet<u8>,
    pub(crate) unserved: Vec<(Tenure, u8)>,
    /// The Reservation Reports logged on the shard's reservation table while each of its tenures served, counted once
    /// per tenure from its start: a fencer's or an overlapping tenure's Report on the same table in that interval
    /// counts too.
    pub(crate) reports: usize,
    /// The reads and the writes of each view period of the shard's standby wait, in period order.
    pub(crate) waits: Vec<(u64, u64)>,
    /// The index in `waits` of each view period in which a process that started again owed its shard write-back.
    pub(crate) starts: Vec<usize>,
    /// Each view period of the shard's standby wait that ended other than `Exit::Stopped`, in period order.
    pub(crate) wait_exits: Vec<owners::WaitExit>,
    /// Each standby period of the shard that ended at an exit the fleet does not model ([`owners::Wait::models`]),
    /// with the kind of its period, in period order.
    pub(crate) unmodeled_waits: Vec<String>,
    /// What the shard's supervisors and the incarnations of its owner processes did, in order, which the
    /// Starting-order oracle judges ([`supervised::starting_order`]).
    pub(crate) supervised: Vec<supervised::Supervised>,
    pub(crate) judged: Judged,
}

impl ShardReport {
    /// Whether the shard recovered at boot and again after its crash with no blocker, and both tenures served
    /// every object of their sweeps.
    fn restarted_twice(&self) -> bool {
        let swept = |recovered: &Recovered| {
            recovered
                .sweep
                .is_some_and(|(requested, served)| requested == served)
        };
        let order: Vec<bool> = self.recoveries.iter().map(|r| r.after_crash).collect();
        self.blockers.is_empty() && order == [false, true] && self.recoveries.iter().all(swept)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verdicts {
    pub(crate) one_owner: Verdict,
    pub(crate) keeps_volume: Verdict,
    pub(crate) retained: Verdict,
    pub(crate) settles: Verdict,
    pub(crate) within_share: Verdict,
    pub(crate) untouched: Verdict,
    /// Fleet oracle F4, in a run whose reconciler actors write the census.
    pub(crate) census: Option<Verdict>,
    /// The fence-before-admission check, in a run on the `az` or the `large` layout.
    pub(crate) fenced: Option<Verdict>,
}

impl Verdicts {
    /// The verdicts of a report no judgment has read, each `Unrun`: `Fleet::report` holds them while it builds the
    /// report, which [`Report::judged`] then judges whole.
    fn unjudged() -> Self {
        let unrun = || Verdict::Unrun("the report was not judged");
        Self {
            one_owner: unrun(),
            keeps_volume: unrun(),
            retained: unrun(),
            settles: unrun(),
            within_share: unrun(),
            untouched: unrun(),
            census: None,
            fenced: None,
        }
    }

    pub(crate) fn named(&self) -> Vec<(&'static str, &Verdict)> {
        let mut named = vec![
            ("one owner per tenure", &self.one_owner),
            ("volume kept", &self.keeps_volume),
            ("retained set", &self.retained),
            ("settle or blocker", &self.settles),
            ("host share", &self.within_share),
            ("untouched shards", &self.untouched),
        ];
        named.extend(self.census.iter().map(|census| ("census cap", census)));
        let fenced = self.fenced.iter();
        named.extend(fenced.map(|fenced| ("fence before admission", fenced)));
        named
    }
}

pub(crate) const HOSTILE: &str = "a hostile profile earns no credit";
pub(crate) const INCOMPLETE: &str =
    "a shard of a legal run did not complete its boot and its restart after the crash";
pub(crate) const TOOK_OVER: &str = "a legal run recorded an owner change";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) identity: String,
    pub(crate) config: Config,
    pub(crate) shards: Vec<ShardReport>,
    pub(crate) verdicts: Verdicts,
    /// The owner changes between adjacent versions of the shard records.
    pub(crate) takeovers: u32,
    pub(crate) crashes: u32,
    pub(crate) rounds: u64,
    pub(crate) reconciled: Reconciled,
    /// Whether the profile's plant changed the run, or the simulated writer of `Scenario::SlotMoved` moved the slot.
    /// A slot-moved run counts from the commit of that move under every profile, so under a hostile profile it reads
    /// planted from the move on and its profile's plant shows by its own effect in the log. A plant armed inside the
    /// deploy gate counts from the first verdict of a gate rule that its branch changed. A plant under which the wave's
    /// sink withholds requests (`RequestDropped`, and `UnrestartedHealthy` beside its gate branch) counts from the
    /// first request the sink withheld.
    pub(crate) planted: bool,
    pub(crate) decisions: u64,
    /// The decisions of `decisions` that record a host scenario's runnable actors, one a round from the hosts' start
    /// on (`draws::ACTORS`).
    pub(crate) actor_turns: u64,
    pub(crate) tape: Vec<u8>,
    pub(crate) hosts: HostLog,
    /// The oracles' inputs, which a control alters and judges again.
    pub(crate) evidence: Evidence,
    pub(crate) recon: ReconLog,
    pub(crate) volumes: volumes::VolumeLog,
    pub(crate) zones: zones::ZoneLog,
    pub(crate) degraded: degraded::DegradedLog,
    pub(crate) duties: DutyLog,
    pub(crate) cycles: cycles::CycleLog,
    /// What the deploy waves did, empty outside a wave scenario.
    pub(crate) waves: waves::WaveLog,
    /// Every sealed report and status the run received, which the alarm oracle reads.
    pub(crate) alarm_log: alarms::AlarmLog,
}

/// The shard's records at a tenure's duty exit, each read with no store request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExitRecords {
    /// The `(g, 2 * attempts)` the shard record named in the turn whose duties named the exit; `None` for an exit no
    /// duties turn named.
    pub(crate) named: Option<(u64, u64)>,
    /// Whether a pair other than the tenure's own held the shard's reservation in that turn.
    pub(crate) held_by_other: bool,
    /// The store version of the shard record in that turn: the versions committed up to it are the record the
    /// duties had met when they named the exit. `None` for an exit no duties turn named.
    pub(crate) version: Option<u64>,
    /// The `(g, 2 * attempts)` the shard record named when the tenure closed.
    pub(crate) closed: (u64, u64),
    /// Whether the tenure's duties read their roll due when the tenure closed (`Duties::roll_due`, which stays set
    /// once set): a capture start found no free checkpoint slot, a stage was refused for placement, or the suffix
    /// reached its handoff bound.
    pub(crate) roll_due: bool,
    pub(crate) fenced: Option<u64>,
    pub(crate) withdrawal: Option<crate::failover::serving::Cause>,
    /// Whether the exit's turn read the tenure's lapse verified (`Owner::lapse_verified`) while the duties named
    /// no exit of their own in it: the exit is then the one the owner's state names for the verified lapse.
    pub(crate) lapse_verified: bool,
}

/// What the tenures' serving duties did: the closed tenures whose duties' open ended `Opened` (a tenure whose record
/// names no checkpoint, as on a cold replacement volume, opens with its suffix log closed), the boot tenures that
/// acknowledged their FILL and their INVALIDATE, the duties' reads and writes over every key, and each exit the
/// duties named, with its shard and tenure.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DutyLog {
    pub(crate) opened: u32,
    pub(crate) acknowledged: u32,
    pub(crate) reads: u64,
    pub(crate) writes: u64,
    /// Each tenure whose serving duties ended at an exit, by shard, with that exit and the shard's records it is
    /// judged by.
    pub(crate) exits: Vec<(u32, Tenure, crate::host::Exit, ExitRecords)>,
    /// The faulted boot tenure of a store-result scenario, as the run ended.
    pub(crate) faulted: Option<FaultedDuty>,
    /// Each tenure that `serve::teardown` closed (`Fleet::tear_down`), with its shard and whether the owner shut down
    /// with its parts returned, in close order: a tenure whose turn named a `Rerun`, a `Deposed` or a `Retire` exit, a
    /// tenure that the scripted handoff's episode tore down, which commits the transfer itself and reads the tenure
    /// `Stopped` by `serve::ended` (`Fleet::hand_off`), a tenure whose serving duties stopped on a transfer and that
    /// the fleet then ended (`Fleet::end_transferred`), and a deposed tenure that withdrew in a slot past the cells.
    /// Only a tenure whose
    /// exit is `Rerun` and whose owner shut down reruns, and only while the record still names its host owner; a kept
    /// owner keeps its process from rerunning.
    pub(crate) torn: Vec<(u32, Tenure, bool)>,
    /// The tenures whose recovery line the serving turn read, by shard.
    pub(crate) lines: Vec<(u32, Tenure)>,
    /// The duties' listing calls through their control plane, by volume: those answered with a listing, then those
    /// that failed.
    pub(crate) listings: Vec<(crate::failover::records::VolumeId, (u64, u64))>,
    /// The shards whose tenures' duties were built with no capture policy and no roll cap ([`Fleet::plain`]), in
    /// shard order; every other shard's duties hold both.
    pub(crate) plain: Vec<u32>,
}

/// What the faulted boot tenure of a store-result scenario did: its tenure, whether a write took the armed fault
/// (the duties' actor holds no queued arm), which of the duties' writes on the shard's records first had an unknown
/// reply, whether the duties' store served the scenario's stale read, the duties' writes on the shard record and on
/// the coverage pages, the coverage pages' acknowledged commits when the INVALIDATE was held and when the duties
/// acknowledged it (`None` while unacknowledged), and the shard's recoveries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaultedDuty {
    pub(crate) tenure: Tenure,
    pub(crate) taken: bool,
    pub(crate) timed_out: Option<hosts::DutyWrite>,
    pub(crate) stale_served: bool,
    pub(crate) record_writes: u64,
    pub(crate) page_writes: u64,
    pub(crate) held_at: usize,
    pub(crate) acknowledged_at: Option<usize>,
    pub(crate) recoveries: usize,
    /// The authority's withdrawal cause at run end; `None` if the authority reads `Serving` or the tenure has
    /// stopped. The duties also name `Rerun(Withdrawn)` when a coverage step fails under a serving authority, so
    /// this cause is the evidence that the owner withdrew.
    pub(crate) withdrawal: Option<crate::failover::serving::Cause>,
}

/// `Opened` pairs the checkpoint restored at activation with a checkpoint captured during the resulting tenure.
/// `omitted` counts the entries of `restored` that `named` lacks where each has a ground of its own, up to `u32::MAX`.
/// It is 0 where the entries of the two do not bear out the Publish of `named` ([`Cell::opened`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Opened {
    pub(crate) shard: crate::net::ownership::Shard,
    pub(crate) restored: crate::failover::records::NamedCheckpoint,
    pub(crate) named: crate::failover::records::NamedCheckpoint,
    pub(crate) omitted: u32,
}

/// Every committed version of each shard record, each activation, and the volume counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Evidence {
    pub(crate) histories: Vec<(crate::net::ownership::Shard, Vec<ShardRecord>)>,
    /// The store version of each committed version of each shard record, by shard, in the order of `histories`:
    /// the store double keeps each version a shard-record write commits with its store version.
    pub(crate) shard_versions: Vec<(crate::net::ownership::Shard, Vec<u64>)>,
    /// Each checkpoint whose capture a shard's history recorded, with the count of entries the checkpoint holds and
    /// the capture's landing, one row a cell in the cells' order, so that shard `n`'s row is the `n`th, as in
    /// `Report::shards`; the rules read it by that number (`hosts::captures_of`). Each row lists the seeded
    /// checkpoint, then each one a tenure's serving duties published (`note_capture`). A checkpoint a record
    /// version names and no capture observation found has no row. The landing is the store version the shard
    /// record stood at when the units of the checkpoint's slot last took new bytes, by the World's samples of the
    /// media after each turn of a tenure's serving duties (`World::landings`): zero for the seeded checkpoint,
    /// whose units the media held before the record's first version, and `None` where the World holds no landing
    /// of the capture's cut. It is read from the media and from no version of `histories`, so a capture stands
    /// ahead of the Publish that names it only where a run's units landed before that write (`hosts::captured_by`).
    pub(crate) captures: Vec<
        Vec<(
            crate::failover::records::NamedCheckpoint,
            usize,
            Option<u64>,
        )>,
    >,
    pub(crate) opened: Vec<Opened>,
    /// Every committed version of each volume record the store holds, by volume, oldest first with its store
    /// version: the store double keeps each version a volume-record write commits, and the report reads them without
    /// a store request.
    pub(crate) volume_histories: oracles::VolumeHistories,
    /// Each distinct read of a cell's volume record through `Fleet::volume_now`, taken by a step of the driver or by
    /// the report, with the store version it returned and the record its caller received; `hosts::expected` binds each
    /// to `volume_histories`. The driver's reads are the unenrolled hosts' waits (`Fleet::unnamed_waits`), the settle
    /// checks of the settle phase and of a zone's return (`Fleet::served_with_standby`), the reconciler turn's log,
    /// the wave and successive-recovery logs and a fault script's trigger. Reads through a store client, a role read,
    /// the stranded scan, `Fleet::volume_record` or `Fleet::volume_read` are not logged.
    pub(crate) pair_reads: Vec<oracles::PairRead>,
    pub(crate) activations: Vec<Activation>,
    pub(crate) looks: Vec<(
        crate::net::ownership::Shard,
        Tenure,
        crate::failover::records::VolumeId,
        u64,
    )>,
    pub(crate) volumes: Volumes,
    /// Each committed census version's entry count, zone by zone, and the entries the zones' censuses list when the
    /// run ends.
    pub(crate) censuses: Vec<usize>,
    pub(crate) census_entries: usize,
    /// The fence of every committed version of each coverage page, in a run on the `az` or the `large` layout and in
    /// the two successive cells that offer a deposed tenure, and each tenure's first admitted operation, in a run on
    /// the `az` or the `large` layout.
    pub(crate) fences: Vec<oracles::PageFences>,
    pub(crate) admissions: Vec<oracles::Admission>,
    /// Each shard's settle state when the run ended.
    pub(crate) settled: Vec<oracles::Settled>,
    /// Each shard's largest count of live attaches over its volume record's committed versions, read from
    /// `volume_histories`.
    pub(crate) attached: Vec<(crate::net::ownership::Shard, usize)>,
    /// What the injector lost, which fleet oracle F2 judges against.
    pub(crate) losses: oracles::Losses,
    /// For each shard whose volume the injector marked lost: its generation's rise over the run and the volumes a
    /// create step returned for it.
    pub(crate) replaced: Vec<(u64, usize)>,
    /// Each shard's replacement receipt when the run ended.
    pub(crate) receipts: Vec<Option<crate::failover::loss::Receipt>>,
    /// Each shard's volume's attachment listing in the zone double, every row's instances in listing order, empty
    /// with no zone double.
    pub(crate) listed: Vec<(crate::net::ownership::Shard, Vec<String>)>,
    /// Each shard's attach requests the zone double logged on its volume: each instance with its request count, in
    /// the order of each instance's first request, empty with no zone double.
    pub(crate) requests: Vec<(crate::net::ownership::Shard, Vec<(String, usize)>)>,
    /// Each shard whose final record names a standby, and whether the cell holds a local record for that standby
    /// whose pair is the pair its volume record enrolls for it.
    pub(crate) standby_local: Vec<(crate::net::ownership::Shard, bool)>,
    /// Each shard's census slot host when the run ended, `None` with no slot or no census.
    pub(crate) slots: Vec<(crate::net::ownership::Shard, Option<Host>)>,
    /// The untouched check's inputs: each watch outside an exempt shard, each judged GET to a serving shard during
    /// another shard's recovery with whether it was served, and the count of those served inside the recovery.
    pub(crate) watched: Vec<Watched>,
    pub(crate) neighbour_gets: Vec<(crate::net::ownership::Shard, bool)>,
    pub(crate) overlapped: usize,
    pub(crate) settle: Vec<Settle>,
    pub(crate) host_use: Vec<HostUse>,
    /// Each checkpoint drop the driver recorded, in commit order ([`Fleet::fall_back`]).
    pub(crate) drops: Vec<Dropped>,
    /// The accounts of each shard's history, one row a cell in the cells' order: one account for each activation that
    /// names a cut, in activation order, and none for a history that does not pass.
    pub(crate) accounts: Vec<Vec<Preserved>>,
}

/// `version` identifies the store commit in which `tenure` cleared `checkpoint` from `shard`'s record, and `cause`
/// identifies why the warm load was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dropped {
    pub(crate) shard: crate::net::ownership::Shard,
    pub(crate) tenure: Tenure,
    pub(crate) checkpoint: crate::failover::records::NamedCheckpoint,
    pub(crate) version: u64,
    pub(crate) cause: crate::oracle::LoadCause,
}

impl Report {
    pub(crate) fn activated(&self, shard: crate::net::ownership::Shard) -> Vec<(Tenure, Host)> {
        let entries = self.evidence.activations.iter();
        let listed = (self.shards.iter()).any(|row| row.placement.shard == shard);
        let own = entries.filter(|(of, ..)| listed && *of == shard);
        own.map(|&(_, tenure, host, _)| (tenure, host)).collect()
    }

    #[cfg(test)]
    fn activated_at(&self, at: usize) -> Vec<(Tenure, Host)> {
        self.activated(self.shards[at].placement.shard)
    }

    /// Judges this report's evidence and logs with [`judge`]. For a repairing scenario's copy with empty
    /// `recon.incarnations`, [`judge`] applies the withdrawn rule to determine the settle verdict and returns
    /// `None` for the census verdict.
    pub(crate) fn judged(&self) -> Verdicts {
        judge(self)
    }

    /// The volume-side faults in force when the run ended, as the script of the report's configuration, the firing
    /// rounds its logs and triggers bear out and the shards' receipts give them (`oracles::EndFaults::of`).
    pub(crate) fn end_faults(&self) -> oracles::EndFaults {
        oracles::EndFaults::of(self)
    }

    /// The alarm oracle's verdict over the run's sealed reports and statuses (`alarms::verdict`), evaluated at the
    /// call. The credit leaves it out: the alarm tests judge it for each scenario.
    pub(crate) fn alarms(&self) -> Verdict {
        alarms::verdict(&self.alarm_log, &self.config)
    }

    /// In order: the first serving-duty exit the scenario does not script ([`hosts::unscripted_exit`]), in a host
    /// run and in a restart run; the first rule of the Starting-order oracle a shard's supervision log breaks
    /// ([`supervised::starting_order`]), in every run, which is no verdict of [`Verdicts::named`] and stands in
    /// no list of [`Report::failures`]. Behind those two a host scenario returns its own credit
    /// ([`Report::hosted_credit`]). Every other run returns the first verdict that fails; for a legal run,
    /// `Fail(INCOMPLETE, ..)` when a shard reported a blocker or lacks one of its two swept recoveries, then
    /// `Fail(TOOK_OVER, ..)` when a record changed owner; the first verdict that is `Unrun` or `Inconclusive`;
    /// `Unrun(HOSTILE)` for a hostile run; `Pass`.
    pub(crate) fn credit(&self) -> Verdict {
        if let Some(failed) = hosts::unscripted_exit(self) {
            return failed;
        }
        if let Some(failed) = supervised::starting_order(self) {
            return failed;
        }
        let scenario = self.config.scenario;
        if scenario.hosted() {
            return self.hosted_credit();
        }
        let verdicts = self.verdicts.named();
        if let Some(failed) = self.failures().next() {
            return failed.clone();
        }
        let legal = self.config.profile == Profile::Legal;
        let incomplete = self.shards.iter().find(|shard| !shard.restarted_twice());
        if let (true, Some(shard)) = (legal, incomplete) {
            let at = format!("shard {}", shard.placement.shard.get());
            return Verdict::Fail(INCOMPLETE, at);
        }
        if legal && self.takeovers != 0 {
            return Verdict::Fail(TOOK_OVER, format!("{} owner changes", self.takeovers));
        }
        let undecided = verdicts.iter().find(|(_, verdict)| !verdict.passed());
        match undecided {
            Some((_, verdict)) => (*verdict).clone(),
            None if legal => Verdict::Pass,
            None => Verdict::Unrun(HOSTILE),
        }
    }

    /// The failed verdicts the credit reads, in the order of [`Verdicts::named`]: every `Verdict::Fail`, less, in a
    /// host scenario whose prober premise failed, the settle verdict's [`oracles::UNSETTLED`]. The credit returns the
    /// first of them, and a catalog entry that requires a failure reads them all (`catalog::Entry::met`).
    pub(crate) fn failures(&self) -> impl Iterator<Item = &Verdict> {
        let excusing = self.config.scenario.hosted() && self.recon.premise_failed;
        let named = self.verdicts.named().into_iter();
        named.filter_map(move |(name, verdict)| {
            let excused = excusing
                && name == "settle or blocker"
                && verdict.rule() == Some(oracles::UNSETTLED);
            (matches!(verdict, Verdict::Fail(..)) && !excused).then_some(verdict)
        })
    }

    /// A host scenario's credit: the first failed verdict ([`Report::failures`]), then the scenario's first broken
    /// outcome or missing witness, then any verdict for a mismatch between a shard's record history and its store
    /// versions ([`hosts::unpaired`]), then the first other verdict the scenario judges that did not pass, and
    /// for a hostile profile `Unrun(HOSTILE)`.
    fn hosted_credit(&self) -> Verdict {
        let scenario = self.config.scenario;
        let verdicts = self.verdicts.named();
        if let Some(failed) = self.failures().next() {
            return failed.clone();
        }
        let expected = hosts::expected(self);
        if !expected.passed() {
            return expected;
        }
        if let Some(unpaired) = hosts::unpaired(self) {
            return unpaired;
        }
        let open = (verdicts.iter()).find(|(name, v)| !v.passed() && scenario.judges(name));
        match (open, self.config.profile) {
            (Some((_, verdict)), _) => (*verdict).clone(),
            (None, Profile::Hostile(..) | Profile::Arm(_)) => Verdict::Unrun(HOSTILE),
            (None, Profile::Legal) => Verdict::Pass,
        }
    }

    /// One line: the root, the host and shard counts, each verdict, the credit and the identity. A hostile run's
    /// line ends with its plant and index.
    pub(crate) fn summary(&self) -> String {
        let verdicts: Vec<String> = (self.verdicts.named().iter())
            .map(|(name, verdict)| format!("{name} {}", verdict.word()))
            .collect();
        let plant = match self.config.profile {
            Profile::Legal => String::new(),
            Profile::Hostile(plant, at) => format!("; plant {plant:?} at {at}"),
            Profile::Arm(hostile) => format!("; profile {}", hostile.name()),
        };
        format!(
            "fleet: root {} hosts {} shards {}: {}; credit {}; identity {}{plant}",
            self.config.root,
            self.config.shape.members(),
            self.config.shape.shards,
            verdicts.join("; "),
            self.credit().word(),
            self.identity,
        )
    }

    /// The output includes the summary, configuration, run counts, and tape hash. Host runs include one line with
    /// host log counts and lists. Reconciler runs include one line with reconciler counts and logs. Each shard has one
    /// line. The output also includes a hash of the entire report's `Debug` form, including oracle inputs and held
    /// starts (`HostLog::held`).
    pub(crate) fn lines(&self) -> Vec<String> {
        let id = &self.identity;
        let mut lines = vec![
            self.summary(),
            format!("fleet: {id} configuration {:?}", self.config),
            format!(
                "fleet: {id} takeovers {} crashes {} rounds {} reconciler ticks {} records without standby {} decisions {} actor-turns {} tape {}",
                self.takeovers,
                self.crashes,
                self.rounds,
                self.reconciled.ticks,
                self.reconciled.unnamed,
                self.decisions,
                self.actor_turns,
                hex(&Sha256::digest(&self.tape)),
            ),
        ];
        let duties = &self.duties;
        lines.push(format!(
            "fleet: {id} duties opened {} acknowledged {} reads {} writes {} exits {:?} torn {:?} lines {:?} listings {:?}",
            duties.opened,
            duties.acknowledged,
            duties.reads,
            duties.writes,
            duties.exits,
            duties.torn,
            duties.lines,
            duties.listings
        ));
        if self.config.scenario.hosted() {
            let log = &self.hosts;
            lines.push(format!(
                "fleet: {id} hosts nominations {} addressed {} vetoes {} contested {} stale-replies {} unmatched-probes {} repair-demands {} host-losses {} lapsed {} lapsed-acted {} overlapped {} unslotted {} rerun-dropped {} rerun-pending {} rerun-displaced {} refused-reruns {} gray-readings {} reports {} refused {} exempt {:?} loads-beside-service {} served-beside-load {} twins {} withdrawals {:?} unwithdrawn {} stale-hits {} headrooms {:?} stores {:?} takeovers {:?} handoffs {:?} parks {:?} role-changes {:?} boot {:?} fired {:?} arrivals {:?} left-out {:?}",
                log.nominations,
                log.addressed,
                log.vetoes,
                log.contested,
                log.stale_replies,
                log.unmatched_probes,
                log.repair_demands,
                log.host_losses,
                log.lapsed,
                log.lapsed_acted,
                log.overlapped,
                log.unslotted,
                log.rerun_dropped,
                log.rerun_pending,
                log.rerun_displaced,
                log.refused_reruns,
                log.gray_readings,
                log.reports,
                log.refused,
                log.exempt,
                log.loads_beside_service,
                log.served_beside_load,
                log.twin_started,
                log.withdrawals,
                log.unwithdrawn,
                log.stale_hits,
                log.headrooms,
                log.stores,
                log.takeovers,
                log.handoffs,
                log.parks,
                log.role_changes,
                log.boot,
                log.fired,
                log.arrivals,
                log.left_out,
            ));
        }
        if self.config.scenario.repairs() {
            let recon = &self.recon;
            lines.push(format!(
                "fleet: {id} reconciler ticks {} orders {} incarnations {:?} reservations {} contended {} at-cap {} refused-full {} condition {} stale {} releases {} reclaims {:?} restarts {} crashed {:?} crash-writes {:?} crash-aim {:?} unordered {} rewrites {} after-settle {:?} breach {:?} fixpoint-ticks {} cap-below {:?} uncovered {:?} settle {:?} designations {:?} blockers {:?} refusals {:?} census {:?}",
                recon.calls,
                recon.orders,
                recon.incarnations,
                recon.reservations,
                recon.contended,
                recon.at_cap,
                recon.refused_full,
                recon.condition,
                recon.stale(),
                recon.releases,
                recon.reclaims,
                recon.restarts,
                recon.crashed,
                recon.crash_writes,
                recon.crash_aim,
                recon.unordered,
                recon.rewrites,
                recon.after_settle,
                recon.breach,
                recon.fixpoint_ticks,
                recon.cap_below,
                recon.uncovered,
                recon.settle,
                recon.designations,
                recon.blockers,
                recon.refusals,
                self.evidence.censuses,
            ));
        }
        if self.config.scenario.repairs() {
            let volumes = &self.volumes;
            lines.push(format!(
                "fleet: {id} volumes stalled {:?} lost {:?} retained {} latched {} released {} calls-at-release {:?} calls {} made {} created {:?} flipped {} cold {:?} fresh-refused {:?} crashed {:?} replaced {:?} stranded {:?}",
                volumes.stalled,
                volumes.lost,
                volumes.retained,
                volumes.latched,
                volumes.released,
                volumes.calls_at_release,
                volumes.calls,
                volumes.made,
                volumes.created,
                volumes.flipped,
                volumes.cold,
                volumes.fresh_refused,
                volumes.crashed,
                self.evidence.replaced,
                volumes.stranded,
            ));
        }
        if self.config.zoned() {
            let zones = &self.zones;
            lines.push(format!(
                "fleet: {id} zones down {:?} returned {} unplaced {:?} impaired {:?} down-writes {} down-releases {} down-calls {} down-requests {:?} leftover {:?} down-ends {:?} end-ticks {:?} reclaimed {} other-moved {:?} other-censuses {:?} restarts {:?} deposed {:?} acknowledged {} fence-writes {} settled-in {:?} admissions {}",
                zones.down,
                zones.returned,
                zones.unplaced,
                zones.impaired,
                zones.down_writes,
                zones.down_releases,
                zones.down_calls,
                zones.down_requests,
                zones.leftover,
                zones.down_ends,
                zones.end_ticks,
                zones.reclaimed,
                zones.other_moved,
                zones.other_censuses,
                zones.restarts,
                zones.deposed,
                zones.acknowledged,
                zones.fence_writes,
                zones.settled_in,
                self.evidence.admissions.len(),
            ));
            if self.config.scenario == Scenario::ZonePaused {
                let last = lines.last_mut().expect("the zones line");
                last.push_str(&format!(
                    " dropped {} detached {}",
                    zones.dropped, zones.detached
                ));
            }
        }
        let degraded = &self.degraded;
        let restarts = &degraded.restarts;
        if !degraded.planes.is_empty()
            || !degraded.windows.is_empty()
            || !restarts.incarnations.is_empty()
        {
            let windows: Vec<String> = (degraded.windows.iter())
                .map(|window| {
                    let during = window.during().map(|(_, sent)| sent.len());
                    let first = window.first().map(|(_, sent)| sent.len());
                    format!(
                        "{:?} fired {} healed {:?} during {during:?} first {first:?}",
                        window.action,
                        window.fired,
                        window.healed()
                    )
                })
                .collect();
            let planes: Vec<String> = (degraded.planes.iter())
                .map(|plane| {
                    format!(
                        "zone {} fired {} healed {:?} requests {} first {:?} ticks {} refused {} taken {:?}",
                        plane.zone,
                        plane.fired,
                        plane.healed,
                        plane.during.len(),
                        plane.first.as_ref().map(Vec::len),
                        plane.ticks,
                        plane.refused,
                        (plane.at_fire.taken, plane.at_close.as_ref().map(|at| at.taken)),
                    )
                })
                .collect();
            let serving = &degraded.serving;
            let holds: Vec<String> = (serving.holds.iter())
                .map(|held| {
                    let round = |mark: Option<degraded::Mark>| mark.map(|mark| mark.round);
                    format!(
                        "s{} n{} held {} healed {:?} acknowledged {:?}",
                        held.shard,
                        held.n,
                        held.held.round,
                        round(held.at_heal),
                        round(held.acknowledged)
                    )
                })
                .collect();
            let served = (serving.gets.iter()).filter(|get| get.served == Some(true));
            lines.push(format!(
                "fleet: {id} degraded planes {planes:?} windows {windows:?} ticks {} delayed {} charged {} holds {holds:?} gets {} served {} fills {:?} store {:?} deferred {} duty-charged {} restarts {:?} boots {:?}",
                degraded.ticks.len(),
                degraded.delayed,
                degraded.charged,
                serving.gets.len(),
                served.count(),
                serving.fills,
                serving.store,
                serving.deferred,
                serving.charged,
                (restarts.incarnations.iter())
                    .map(|of| (of.round, of.from, &of.ending, &of.commands))
                    .collect::<Vec<_>>(),
                restarts.boots,
            ));
        }
        if self.config.scenario == Scenario::Cycles {
            lines.push(format!("fleet: {id} {}", self.cycles.line()));
        }
        if matches!(self.config.scenario, Scenario::SingleLoss(_)) {
            lines.push(format!("fleet: {id} {}", lost::line(self)));
        }
        for shard in &self.shards {
            lines.push(format!(
                "fleet: {id} shard {} zone {} owner {} standby {} attempts {} neighbour {}/{} objects {:?} reports {} blockers {:?} activated {:?} recoveries {:?} waits {:?} wait-exits {:?} unmodeled-waits {:?}",
                shard.placement.shard.get(),
                shard.placement.zone.0,
                shard.owner.get(),
                shard.standby.get(),
                shard.attempts,
                shard.neighbour.served,
                shard.neighbour.offered,
                shard.requested,
                shard.reports,
                shard.blockers,
                self.activated(shard.placement.shard),
                shard.recoveries,
                shard.waits,
                shard.wait_exits,
                shard.unmodeled_waits,
            ));
        }
        let whole = Sha256::digest(format!("{self:?}").as_bytes());
        lines.push(format!("fleet: {id} report {}", hex(&whole)));
        lines
    }

    /// The hash of [`Report::lines`].
    pub(crate) fn digest(&self) -> String {
        hex(&Sha256::digest(self.lines().join("\n").as_bytes()))
    }

    pub(crate) fn recording(&self) -> Recording {
        Recording {
            identity: self.identity.clone(),
            tape: self.tape.clone(),
        }
    }
}

/// A run's identity and its decision tape, which [`replay`] reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recording {
    pub(crate) identity: String,
    pub(crate) tape: Vec<u8>,
}

/// A wait or a pre-loss sweep that spent its budget with its condition still false, or a volume loss that
/// [`Fleet::record_loss`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stall {
    pub(crate) identity: String,
    /// The shard whose recovery waited, or `None` for a wait on GET outcomes.
    pub(crate) shard: Option<u32>,
    pub(crate) waited: &'static str,
    /// The fleet round the wait ended at.
    pub(crate) round: u64,
}

/// Why a run returned no report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stopped {
    /// The shape or the request count is past a limit; no draw or allocation preceded the refusal.
    Shape(bounds::Refused),
    /// The replayed configuration's identity differs from the recording's; the tape was not read.
    Identity { recorded: String, replayed: String },
    /// The chooser refused a decision before it applied: its candidates differ from the tape's, the tape ran
    /// short, or its record is malformed or selects no candidate. A tape with bytes past the run's last decision
    /// is refused once that decision applied.
    Choice(Refusal),
    /// A wait passed its turn budget. The run's verdicts are undecided and its tape is dropped.
    Stalled(Stall),
    /// The profile refuses an episode of the scenario's script; no draw preceded the refusal.
    Inadmissible(faults::Inadmissible),
}

impl From<Refusal> for Stopped {
    fn from(refusal: Refusal) -> Self {
        Self::Choice(refusal)
    }
}

/// The run's verdicts over its evidence, its reconcilers' log, its volume faults, its configuration and its crash
/// count, as [`Report::judged`] judges them: the settle verdict by F5 when reconcilers ran, which reads `faults`,
/// the volume log beside the faults the script and the receipts hold in force at the run's end
/// ([`Report::end_faults`]), by the withdrawn rule when zero reconcilers ran in a host scenario, and by the restart bound
/// otherwise, the census verdict when reconcilers ran, and the fence verdict on a zoned layout. Reconcilers ran
/// when a repairing scenario records a `recon.incarnations` entry. `Fleet::report` writes one entry per
/// reconciler actor.
fn judge(report: &Report) -> Verdicts {
    let Report {
        config,
        crashes,
        shards,
        evidence,
        recon,
        ..
    } = report;
    let (crashes, faults) = (*crashes, (&report.volumes, &report.end_faults()));
    let repairs = config.scenario.repairs() && !recon.incarnations.is_empty();
    let cap = usize::from(config.shape.cap);
    let placed = |of: crate::net::ownership::Shard| {
        let mut logged = (shards.iter()).filter(|shard| shard.placement.shard == of);
        match (logged.next(), logged.next()) {
            (Some(shard), None) => Some(shard),
            _ => None,
        }
    };
    let mut settling: Vec<u32> = (evidence.settle.iter())
        .map(|row| row.shard.get())
        .collect();
    settling.sort_unstable();
    let by_roster = |judged: Verdict| match judged {
        failed @ Verdict::Fail(..) => failed,
        _ if !settling.iter().copied().eq(1..=config.shape.shards) => {
            let shards = config.shape.shards;
            let at = format!("settle rows of shards {settling:?} in a shape of {shards}");
            Verdict::Fail(oracles::SETTLE_ROWS, at)
        }
        judged => judged,
    };
    let timed = |row: &oracles::Settle| {
        let crashed = |shard: &ShardReport| {
            let behind = shard.recoveries.iter().filter(|r| r.after_crash);
            behind.map(|r| r.rounds).eq(row.rounds.iter().copied())
        };
        placed(row.shard).is_some_and(crashed)
    };
    let by_recoveries = |judged: Verdict| match judged {
        failed @ Verdict::Fail(..) => failed,
        judged => match evidence.settle.iter().find(|row| !timed(row)) {
            Some(row) => Verdict::Fail(oracles::UNTIMED, format!("shard {}", row.shard.get())),
            None => judged,
        },
    };
    let restarted = || oracles::settles(&evidence.settle, SETTLE_ROUNDS, crashes);
    Verdicts {
        one_owner: oracles::one_owner(&evidence.histories, &evidence.activations),
        keeps_volume: oracles::keeps_volume(
            &evidence.histories,
            evidence.volumes,
            crashes,
            &evidence.losses,
        ),
        retained: oracles::retained_set(report),
        settles: match (config.scenario.hosted(), repairs) {
            (_, true) => oracles::settled(&evidence.settled, recon, faults),
            (true, false) => by_recoveries(by_roster(oracles::unsettled(&evidence.settle))),
            (false, false) => by_recoveries(by_roster(restarted())),
        },
        within_share: oracles::within_share(&evidence.host_use),
        untouched: oracles::untouched(
            &evidence.watched,
            &evidence.neighbour_gets,
            evidence.overlapped,
        ),
        census: repairs
            .then(|| oracles::census(&evidence.censuses, (cap, config.shape.zones), recon)),
        fenced: (config.zoned())
            .then(|| oracles::fenced_before_admission(&evidence.fences, &evidence.admissions)),
    }
}

/// Runs `config` with decisions drawn from its root.
///
/// # Errors
///
/// `Stopped::Shape` and `Stopped::Stalled`, as [`Stopped`] states them.
///
/// # Panics
///
/// As `play_within` states.
pub(crate) fn run(config: &Config) -> Result<Report, Stopped> {
    play(config, || Draws::record(config.root))
}

/// One report for each configuration the fleet tests run through [`run_shared`], in first-run order.
#[cfg(test)]
type SharedRuns = Vec<(Config, Arc<std::sync::OnceLock<Result<Report, Stopped>>>)>;

/// [`run`] once per configuration in a test process: the first call for `config` runs it, and every later call
/// returns a copy of that report. A run is a function of its configuration, which the pinned runs show by digest in
/// fresh processes, so the tests that read an unplanted run's report share one run of it. A call waits only for a
/// first run of its own configuration. The calling thread's armed controls are refused before the lookup, as a run
/// refuses them, so a cached report never stands in for that check.
#[cfg(test)]
pub(crate) fn run_shared(config: &Config) -> Result<Report, Stopped> {
    refuse_armed_controls();
    refuse_armed_cases("a shared run");
    static RUNS: std::sync::Mutex<SharedRuns> = std::sync::Mutex::new(Vec::new());
    let once = {
        let mut runs = RUNS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match runs.iter().find(|(of, _)| of == config) {
            Some((_, once)) => Arc::clone(once),
            None => {
                let once = Arc::new(std::sync::OnceLock::new());
                runs.push((*config, Arc::clone(&once)));
                once
            }
        }
    };
    once.get_or_init(|| run(config)).clone()
}

#[cfg(test)]
fn refuse_armed_cases(entry: &str) {
    held_attach::refuse_armed(entry);
    ended::refuse_armed(entry);
    owners::refuse_armed(entry);
    handoff_faults::refuse_armed(entry);
    handoff_deadline::refuse_armed(entry);
    topology::refuse_armed(entry);
    let seeded = volumes::SEEDED.get();
    assert!(
        seeded.is_none(),
        "the replacement media are seeded, and {entry} stands for zeroed media: {seeded:?}"
    );
    let no_retry = crate::host::recover::NO_RETRY.with(std::cell::Cell::get);
    assert!(
        !no_retry,
        "NO_RETRY is armed, and {entry} stands for a run whose recoveries retry"
    );
}

/// Runs `config` with the decisions of `recording`.
///
/// # Errors
///
/// Each [`Stopped`] variant, as it states. `Stopped::Identity` precedes every other check.
///
/// # Panics
///
/// As `play_within` states.
pub(crate) fn replay(config: &Config, recording: &Recording) -> Result<Report, Stopped> {
    let replayed = config.identity();
    if replayed != recording.identity {
        let recorded = recording.identity.clone();
        return Err(Stopped::Identity { recorded, replayed });
    }
    #[cfg(test)]
    refuse_armed_cases("a replay");
    #[cfg(test)]
    REPLAYS.with(|count| count.set(count.get() + 1));
    play(config, || Draws::replay(recording.tape.clone()))
}

#[cfg(test)]
thread_local! {
    /// The calls of [`replay`] on this thread that ran a configuration from its recording's tape; a call refused
    /// for the recording's identity counts none.
    static REPLAYS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The calling thread's count of [`replay`] calls that ran a tape. A test reads it before and after a check that
/// states a replay, so the check fails when it replays nothing.
#[cfg(test)]
pub(crate) fn replays() -> u64 {
    REPLAYS.with(std::cell::Cell::get)
}

fn play(config: &Config, draws: impl FnOnce() -> Draws) -> Result<Report, Stopped> {
    play_within(config, draws, WAIT_ROUNDS)
}

/// `play_within` checks the shape for the tenure slots the run allocates, the request count, the scenario's
/// admission of the shape and the profile's admission of every episode of the scenario's script before it calls
/// `draws`. Each wait of the run takes at most `wait` turns.
///
/// # Panics
///
/// When a thread-local test control that `refuse_armed_controls` names is armed on the thread, before `draws`
/// runs: each changes what a recovery, a load, a tenure, an agent or the zone loop does, and the run's identity
/// encodes none of them. On a GET the driver's own client refuses for local pressure.
fn play_within(
    config: &Config,
    draws: impl FnOnce() -> Draws,
    wait: u32,
) -> Result<Report, Stopped> {
    config.shape.check().map_err(Stopped::Shape)?;
    bounds::tenures(config.slots()).map_err(Stopped::Shape)?;
    bounds::requests(config.requests).map_err(Stopped::Shape)?;
    config.admits().map_err(Stopped::Shape)?;
    // Each owner of a host scenario acknowledges an INVALIDATE of object 1, and a GET draws among the others. In the
    // drawn cycles each return of a shard also acknowledges an INVALIDATE of an object of its own, and the next
    // recovery's sweep or a GET needs an object outside them: `cycles::objects` covers every return the slot ledger
    // admits one shard, with or without a GET.
    let short = match config.scenario {
        Scenario::Cycles => config.shape.objects < cycles::objects(),
        _ => config.requests > 0 && config.shape.objects < 2,
    };
    if config.scenario.hosted() && short {
        return Err(Stopped::Shape(bounds::Refused::Objects(
            config.shape.objects,
        )));
    }
    // An unarmed handoff fault cell runs no crash episode of its own either.
    let members = config.shape.hosts as usize * usize::from(config.shape.zones);
    let (episodes, _) = config.script();
    let script = episodes.len();
    let faults = Faults::new(episodes, members);
    faults
        .admit(config.profile)
        .map_err(Stopped::Inadmissible)?;
    let doubles = match config.scenario.repairs() {
        true => config.shape.zones,
        false => 0,
    };
    faults
        .admit_planes(doubles)
        .map_err(Stopped::Inadmissible)?;
    // A regressed read of the serving duties serves a version below one a client already read, and a read under
    // another namespace a record of another store instance, each a kill fault of the store that no episode carries;
    // under `NamespaceUnserved` at the duty cell, whose tenure the read addresses, the read serves neither. The
    // reconciler's aimed read is an episode of its own.
    let regressed = match config.scenario {
        Scenario::PageRegressed | Scenario::RecordRegressed => true,
        Scenario::RecordNamespace => !config.planted_at(Plant::NamespaceUnserved, hosts::DUTY_CELL),
        _ => false,
    };
    let kill = faults::Kind::Hostile(faults::Hostile::StoreKill);
    if regressed && !kill.admitted(config.profile) {
        let refused = faults::Inadmissible {
            episode: script,
            kind: kill,
        };
        return Err(Stopped::Inadmissible(refused));
    }
    let _guards = guards(config);
    Fleet::play(config, draws(), wait)
}

/// The guards a run of `config`'s fleet holds while it takes its turns, each released when the value drops: the
/// host agent mutant `config` plants, inline recovery, and the four plants a control arms for the whole run,
/// [`Plant::IgnoredShare`], [`Plant::AckOnUnknown`], [`Plant::LostProbersCounted`] and the zone loop's part of
/// [`Plant::EnrollBack`]. `Fleet::report` reads the first
/// three plants from the configuration, the duty writes' unknown replies and the thread's bypass record, so a test
/// that plays a caller's configuration by hand (`Fleet::play_script`) holds these guards as `play_within` does.
///
/// # Panics
///
/// As [`AgentPlant::set`] states.
fn guards(
    config: &Config,
) -> (
    AgentPlant,
    Inline,
    IgnoredShare,
    AckOnUnknown,
    LostProbersCounted,
    Unshown,
) {
    // The agent guard refuses the armed controls, so it is set ahead of the guards that arm this run's own plants.
    let agent = AgentPlant::set(config);
    (
        agent,
        Inline::set(),
        IgnoredShare::set(config.planted(Plant::IgnoredShare)),
        AckOnUnknown::set(config.planted(Plant::AckOnUnknown)),
        LostProbersCounted::set(config.planted(Plant::LostProbersCounted)),
        Unshown::set(config.planted(Plant::EnrollBack)),
    )
}

/// Arms the host agent mutant a run's plant names (`Plant::EmitOnce`, `Plant::UnhealthyOnAnyHold`,
/// `Plant::EnrollBack`) on the calling
/// thread for the life of the value, and disarms it when dropped, an unwound run included. One guard at a time holds
/// a thread's agent plants: [`AgentPlant::set`] refuses a thread that already arms one, with every other control
/// `refuse_armed_controls` names, and [`AgentPlant::fired`] reads the agent's flag only while one is armed.
struct AgentPlant(Option<&'static str>);

impl AgentPlant {
    fn of(config: &Config) -> Option<&'static str> {
        if config.planted(Plant::EmitOnce) {
            Some("published-only")
        } else if config.planted(Plant::UnhealthyOnAnyHold) {
            Some("any-hold")
        } else if config.planted(Plant::EnrollBack) {
            Some("unmarked")
        } else {
            None
        }
    }

    /// # Panics
    ///
    /// When a thread-local test control that `refuse_armed_controls` names is already armed on the calling thread, a
    /// host agent plant among them. A run under one would take turns its identity does not encode, and this guard's
    /// drop would disarm an agent plant of the same name that its owner still holds.
    fn set(config: &Config) -> Self {
        refuse_armed_controls();
        let plant = Self::of(config);
        if let Some(plant) = plant {
            crate::host::agent::tests::arm(plant);
        }
        Self(plant)
    }

    /// Whether the agent mutant `config` plants changed an agent's decision on the calling thread while a guard arms
    /// it. The agent's flag stays set after a guard drops, until the next one arms a plant, so a reading with no
    /// plant armed is false whatever an earlier run on the thread left.
    fn fired(config: &Config) -> bool {
        Self::of(config).is_some()
            && crate::host::agent::tests::armed()
            && crate::host::agent::tests::fired()
    }
}

impl Drop for AgentPlant {
    fn drop(&mut self) {
        if let Some(plant) = self.0 {
            crate::host::agent::tests::disarm(plant);
        }
    }
}

/// Sets `coverage::ACK_ON_UNKNOWN` on the calling thread for the life of the value when the run plants
/// [`Plant::AckOnUnknown`], and clears it when dropped, an unwound run included.
struct AckOnUnknown(bool);

impl AckOnUnknown {
    fn set(planted: bool) -> Self {
        crate::storage::page_coverage::ACK_ON_UNKNOWN.with(|plant| plant.set(planted));
        Self(planted)
    }
}

impl Drop for AckOnUnknown {
    fn drop(&mut self) {
        if self.0 {
            crate::storage::page_coverage::ACK_ON_UNKNOWN.with(|plant| plant.set(false));
        }
    }
}

/// Sets `zone_loop::plan::LOST_PROBERS_COUNTED` on the calling thread for the life of the value when the run plants
/// [`Plant::LostProbersCounted`], and clears it when dropped, an unwound run included.
struct LostProbersCounted(bool);

impl LostProbersCounted {
    fn set(planted: bool) -> Self {
        crate::failover::zone_loop::plan::LOST_PROBERS_COUNTED.with(|plant| plant.set(planted));
        Self(planted)
    }
}

impl Drop for LostProbersCounted {
    fn drop(&mut self) {
        if self.0 {
            crate::failover::zone_loop::plan::LOST_PROBERS_COUNTED.with(|plant| plant.set(false));
        }
    }
}

/// Sets `zone_loop::UNSHOWN` on the calling thread for the life of the value when the run plants
/// [`Plant::EnrollBack`], and clears it when dropped, an unwound run included.
struct Unshown(bool);

impl Unshown {
    fn set(planted: bool) -> Self {
        crate::failover::zone_loop::UNSHOWN.set(planted);
        Self(planted)
    }
}

impl Drop for Unshown {
    fn drop(&mut self) {
        if self.0 {
            crate::failover::zone_loop::UNSHOWN.set(false);
        }
    }
}

/// Arms storage's limiter bypass (every recovery charge fits) on the calling thread for the life of the value when
/// `on`, and disarms it when dropped, an unwound run included. Arming clears the thread's record of a bypassed
/// charge (`recovery::io_share`'s `BYPASSED`), so the run's report reads the charges of its own run.
struct IgnoredShare(bool);

impl IgnoredShare {
    fn set(on: bool) -> Self {
        if on {
            crate::storage::BYPASSED_SHARE.with(|bypassed| bypassed.set(false));
            crate::storage::IGNORE_SHARE.with(|ignore| ignore.set(true));
        }
        Self(on)
    }
}

impl Drop for IgnoredShare {
    fn drop(&mut self) {
        if self.0 {
            crate::storage::IGNORE_SHARE.with(|ignore| ignore.set(false));
        }
    }
}

/// Panics by name when one of these thread-local test controls is armed on the calling thread, each read by a
/// fleet run's recoveries, warm loads, serving tenures, host agents or zone loop: `checkpoint::PLANT`, the recovery
/// helpers' `PARK`, the zone loop's `LOST_PROBERS_COUNTED`, the fencer's `KEEPS_COMMAND`, the write guard, the host
/// agent, serving duties, planned exit machine and restart plants, the coverage plants `ACK_ON_UNKNOWN`,
/// `UNBOUND_REPLIES` and `SHRINKS`, the
/// recovery share's `IGNORE` and `NO_RESERVE`, the warm load's `HOLD_SKIPS_RESTORE`, `REFUSE_ABSENT`,
/// `RETAIN_ABSENT` and `OVER_RESERVE`, the suffix's `NO_QUEUE` and `FLOORLESS`, the delta replay's `PLANT`, and the
/// checkpoint jobs' `PER_WINDOW`, `KEEP_SUPERSEDED`, `SKIP_UNCLASSIFIED`, `PANIC`, `WINDOW_PANIC`, `REPLAY_PANIC`,
/// `ROOM_REFUSED`, `CHUNKS_REFUSED` and `SEAL_REFUSED`.
/// A fleet run panics if `host::fallback::PLANT` or `failover::flip::plant::BREAK` holds `Some(_)` on the calling
/// thread.
fn refuse_armed_controls() {
    let fallback = crate::host::fallback::PLANT.with(std::cell::Cell::get);
    assert!(
        fallback.is_none(),
        "the fallback's PLANT is armed: {fallback:?}"
    );
    let broken = crate::failover::flip::plant::BREAK.with(std::cell::Cell::get);
    assert!(
        broken.is_none(),
        "the tenure writers' BREAK is armed: {broken:?}"
    );
    let plant = crate::storage::checkpoint::PLANT.with(std::cell::Cell::get);
    assert!(plant.is_none(), "checkpoint::PLANT is armed: {plant:?}");
    let replay = crate::storage::DELTA_REPLAY_PLANT.with(std::cell::Cell::get);
    assert!(replay.is_none(), "delta_replay::PLANT is armed: {replay:?}");
    use crate::storage::{
        RECOVERY_CHUNKS_REFUSED, RECOVERY_KEEP_SUPERSEDED, RECOVERY_PANIC, RECOVERY_PER_WINDOW,
        RECOVERY_REPLAY_PANIC, RECOVERY_ROOM_REFUSED, RECOVERY_SEAL_REFUSED,
        RECOVERY_SKIP_UNCLASSIFIED, RECOVERY_WINDOW_PANIC,
    };
    let jobs = [
        ("PER_WINDOW", &RECOVERY_PER_WINDOW),
        ("KEEP_SUPERSEDED", &RECOVERY_KEEP_SUPERSEDED),
        ("SKIP_UNCLASSIFIED", &RECOVERY_SKIP_UNCLASSIFIED),
        ("PANIC", &RECOVERY_PANIC),
        ("WINDOW_PANIC", &RECOVERY_WINDOW_PANIC),
        ("REPLAY_PANIC", &RECOVERY_REPLAY_PANIC),
        ("ROOM_REFUSED", &RECOVERY_ROOM_REFUSED),
        ("CHUNKS_REFUSED", &RECOVERY_CHUNKS_REFUSED),
    ];
    for (name, control) in jobs {
        let armed = control.with(std::cell::Cell::get);
        assert!(!armed, "the checkpoint jobs' {name} is armed: {armed}");
    }
    let seal = RECOVERY_SEAL_REFUSED.with(std::cell::Cell::get);
    assert!(
        seal.is_none(),
        "the checkpoint jobs' SEAL_REFUSED is armed: {seal:?}"
    );
    let parked = crate::storage::PARK_RECOVERY.with(std::cell::Cell::get);
    assert!(!parked, "the recovery helpers' PARK is armed: {parked}");
    let counted = crate::failover::zone_loop::plan::LOST_PROBERS_COUNTED.with(std::cell::Cell::get);
    assert!(
        !counted,
        "the zone loop's LOST_PROBERS_COUNTED is armed: {counted}"
    );
    let unshown = crate::failover::zone_loop::UNSHOWN.get();
    assert!(!unshown, "the zone loop's UNSHOWN is armed: {unshown}");
    let kept = crate::host::fencer::KEEPS_COMMAND.with(std::cell::Cell::get);
    assert!(!kept, "the fencer's KEEPS_COMMAND is armed: {kept}");
    let guarded = crate::storage::write_guard::armed();
    assert!(!guarded, "the write guard is armed: {guarded}");
    let planted = crate::host::agent::tests::armed();
    assert!(!planted, "a host agent plant is armed: {planted}");
    let planted = crate::host::duties::tests::armed();
    assert!(!planted, "a serving duties plant is armed: {planted}");
    let planted = crate::failover::planned::machine::tests::armed();
    assert!(!planted, "a planned exit machine plant is armed: {planted}");
    let planted = crate::failover::restart::tests::armed();
    assert!(!planted, "a restart plant is armed: {planted}");
    use crate::storage::page_coverage::{ACK_ON_UNKNOWN, SHRINKS, UNBOUND_REPLIES};
    let planted =
        ACK_ON_UNKNOWN.with(std::cell::Cell::get) || UNBOUND_REPLIES.with(std::cell::Cell::get);
    assert!(!planted, "a coverage plant is armed: {planted}");
    let shrinks = SHRINKS.with(std::cell::Cell::get);
    assert!(!shrinks, "the coverage merge's SHRINKS is armed: {shrinks}");
    use crate::storage::warm_sim::{
        FLOORLESS, HOLD_SKIPS_RESTORE, KEPT_PAIRS_ALONE, NO_QUEUE, OVER_RESERVE, REFUSE_ABSENT,
        RETAIN_ABSENT,
    };
    let warm = [
        ("HOLD_SKIPS_RESTORE", &HOLD_SKIPS_RESTORE),
        ("REFUSE_ABSENT", &REFUSE_ABSENT),
        ("RETAIN_ABSENT", &RETAIN_ABSENT),
        ("KEPT_PAIRS_ALONE", &KEPT_PAIRS_ALONE),
        ("OVER_RESERVE", &OVER_RESERVE),
    ];
    for (name, control) in warm {
        let armed = control.with(std::cell::Cell::get);
        assert!(!armed, "the warm load's {name} is armed: {armed}");
    }
    for (name, control) in [("NO_QUEUE", &NO_QUEUE), ("FLOORLESS", &FLOORLESS)] {
        let armed = control.with(std::cell::Cell::get);
        assert!(!armed, "the suffix's {name} is armed: {armed}");
    }
    let ignored = crate::storage::IGNORE_SHARE.with(std::cell::Cell::get);
    assert!(!ignored, "the recovery share's IGNORE is armed: {ignored}");
    let unreserved = crate::storage::NO_RESERVE_SHARE.with(std::cell::Cell::get);
    assert!(
        !unreserved,
        "the recovery share's NO_RESERVE is armed: {unreserved}"
    );
}

/// What a watch compares of a shard between two samples: its record's generation, attempts and owner, and its
/// client's route with the route's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    named: (u64, u32, u64),
    route: Option<HighWater>,
}

/// A process that waits on a shard: its member, and the target and active volume of the shard record version its last
/// role read returned while that read named it standby.
type Waiting = (
    usize,
    crate::failover::retire::Target,
    crate::failover::records::VolumeId,
);

/// `Charge` records the storage share and byte counts for one tenure's attach on its host. `load` is the larger of
/// peak window bytes and load-read bytes; `pass` counts capture-pass read-back bytes ([`device_reads`]).
#[derive(Debug, Clone, Copy)]
struct Charge {
    host: Host,
    share: HostShare,
    load: u64,
    pass: u64,
}

struct Cell {
    world: World,
    placement: Placement,
    reach: records::Reach,
    owner: Host,
    standby: Host,
    local: Stored,
    pair: Pair,
    standby_local: Stored,
    standby_pair: Pair,
    /// The member that holds the shard's current tenure, or held its last one.
    holder: usize,
    /// Whether the boot tenure acknowledged its FILL and its INVALIDATE.
    acknowledged: bool,
    invalidated: BTreeSet<u8>,
    saturated: BTreeSet<u8>,
    /// Each INVALIDATE a tenure held and has not acknowledged: its object, its coverage page's key, and the tenure
    /// that held it. `Cell::close` resolves the entries of the tenure it closes.
    unsettled: Vec<(u8, Key, Tenure)>,
    /// The round the holder's host crashed in.
    lost_at: Option<u64>,
    /// The coverage pages the seeded shard record declares.
    pages: u16,
    recoveries: Vec<Recovered>,
    /// [`ShardReport::slot_reads`].
    slot_reads: Vec<SlotReads>,
    /// A control's read of one device unit, and whether a write of the unit stands ahead of it. Without the write,
    /// each device double built for a process of the cell reads the unit once where it is built, ahead of every
    /// command of that process (`owners::device`). With it, no double issues either command: `activate` stops a warm
    /// attach whose double accepted a write. The two then stand ahead of every command in the capture that
    /// [`Fleet::recovered`] reads of a recovery behind a crash or a loss (`owners::written_and_read`), and in no
    /// other capture. A seeded cell holds none.
    stray_read: Option<(u32, bool)>,
    /// Each entry pairs a sweep's tenure with an eligible object that the sweep's exact count excludes.
    unserved: Vec<(Tenure, u8)>,
    looks: Vec<(Tenure, crate::failover::records::VolumeId, u64)>,
    /// Each tenure that attached, a load that did not open included.
    charges: Vec<Charge>,
    blockers: Vec<String>,
    /// Whether the shard's last recovery ended in a blocker.
    blocked: bool,
    flip_requests: usize,
    void_requests: usize,
    asked: Option<usize>,
    /// The tenures that opened a client session and closed with an authority other than `Serving`.
    withdrawals: usize,
    /// [`ShardReport::reports`].
    reports: usize,
    /// The tenures that closed with their serving duties' open at `Opened`.
    duty_opened: u32,
    /// Each closed tenure whose serving duties ended at an exit, with that exit and the shard's records of the exit's
    /// turn and of the close ([`ExitRecords`]), read with no request, in close order.
    duty_exits: Vec<(Tenure, crate::host::Exit, ExitRecords)>,
    /// Each closed tenure whose serving turn read its recovery line.
    lines: Vec<Tenure>,
    /// The store requests the shard's standby sent to each of the shard's records over the view periods of its
    /// wait, by key.
    waited: std::collections::BTreeMap<Key, u64>,
    /// The reads and the writes of each view period of the shard's standby wait, in period order.
    waits: Vec<(u64, u64)>,
    starts: Vec<usize>,
    /// Each view period of the shard's standby wait that ended other than `Exit::Stopped`, in period order.
    wait_exits: Vec<owners::WaitExit>,
    /// Each standby period of the shard that ended at an exit the fleet does not model, with its period's kind.
    unmodeled_waits: Vec<String>,
    /// Which process waits as the shard's standby, and at what target: the member, and the target and active volume of
    /// the shard record version its last role read returned while that read named it standby. `Fleet::statuses`
    /// states the status that process sends. Three role reads set it: the one of
    /// a view period of its wait (`Fleet::standby_waits`), the one of a takeover's period with its witness that ends
    /// `Exit::Stopped` (`Fleet::take_over`, through `Fleet::publish_read`), and the one of an incarnation that waits
    /// (`Fleet::publish_role`). The host's agent reads it as a `Standby` status until the process holds the shard, its
    /// host stops or pauses, an incarnation's role read returns another role, an incarnation or a witness-bearing
    /// period ends the process at an exit or at a failed role read (`Fleet::end_wait`), or a view period of the waits
    /// or a witness-bearing period that ends `Exit::Stopped` ends it: the stored shard record no longer names it
    /// standby at a view period, the period's reads return records that assign it another role, or a view period ends
    /// other than `Exit::Stopped`. Between a record write and the process's next role read the status stands, as a
    /// process publishes it between two role reads; with no witness-bearing period and no incarnation between, that
    /// read is the next view period's.
    waiting: Option<Waiting>,
    /// The wait of the process whose host the shard record names owner while another member holds the shard, the
    /// target of a planned handoff, from the moment the standby that the record names waits beside it: that standby
    /// takes the entry of `waiting`, and this one stands until the target's own period reads its role, or its wait
    /// ends (`Fleet::end_wait`).
    target_waits: Option<Waiting>,
    /// While a rerun's restart runs, the round its tenure ended, which the recovery's rounds count from.
    rerun_from: Option<u64>,
    /// The tenure whose `Fenced` step a takeover emitted where its compare-and-swap committed, until its bring-up
    /// starts (`Fleet::fence_committed`, `Fleet::rise`).
    fenced: Option<Tenure>,
    /// The object of each GET offered to the shard during another shard's recovery.
    requested: Vec<u8>,
    /// The member whose attach and enrolled pair the seeded volume record holds beside the owner's and the standby's.
    third: Option<(usize, Pair, Stored)>,
    /// Whether the seeded record names the standby.
    seeded_standby: bool,
    /// The hosts that enrolled a pair for the shard during the run, with their local records.
    enrolled: Vec<(usize, Pair, Stored)>,
    /// The blocker the shard carries.
    blocker: Option<crate::failover::zone_loop::status::Blocker>,
    /// The state of the volume the cell runs, as the injector set it.
    device: volumes::Device,
    /// The members whose restart or takeover held at a device step of the cell's volume: with a refusal other than
    /// `RecordedHolder` over a stalled or lost volume, or with no refusal while its fencer kept a command
    /// ([`Fleet::held`]).
    device_holds: BTreeSet<usize>,
    /// The windows of device errors in force on the cell's volume ([`Fleet::device_errors`]).
    erroring: Vec<u64>,
    errored: u32,
    paused: Option<PausedTenure>,
    /// Whether the cell's volume keeps one command of the next recovery fencer whose table is built there
    /// (`faults::Action::KeepCommand`); that recovery takes the flag.
    keeps: std::cell::Cell<bool>,
    /// The last status each production wait of the cell published to its period's status cell (`host::stand_by`),
    /// one for each host whose process waits: its `Standby` phase, its target and the report entry
    /// `host::recover::standing` built from that period's role read. A named standby's wait and an unnamed host's
    /// wait of one cell each keep their own.
    published: std::cell::RefCell<Vec<(Host, crate::host::link::Status)>>,
    /// Whether the last view period of a wait of the cell (`owners::stand_by`) published a
    /// status to its period's status cell.
    period_published: std::cell::Cell<bool>,
    /// What the cell's supervisors and the incarnations of its owner processes did, in order
    /// ([`supervised::Supervised`]).
    supervised: std::cell::RefCell<Vec<supervised::Supervised>>,
    /// Whether the cell runs a replacement volume, which retains nothing.
    cold: bool,
    dropped: bool,
    /// Whether no tenure has served the cell's replacement volume yet: a first activation sets it as it installs the
    /// replacement, and the first tenure whose client session opens there takes it and counts the replacement's cold
    /// start ([`volumes::VolumeLog::cold`]), whichever sequence acquired that tenure.
    cold_start_due: bool,
    fresh_refused: bool,
    /// A marker for a possible retry of a fresh activation: the round that must pass, the replacement volume and the
    /// owner member. A failed role read or an exit that names a rerun sets the marker. So does queuing the
    /// activation's hold as a retry ([`Fleet::queue_held`]) or a crash ending that hold. A retry requires the marked
    /// volume to be active and the marked member's host to have remained owner since the marker's ownership boundary.
    fresh_unread: Option<(u64, crate::failover::records::VolumeId, usize)>,
    /// The count of the shard record's committed versions when the activation `fresh_unread` names last ended: at
    /// its hold, or at the mark of an activation that holds nothing. The retry stands while every later version
    /// names that member's host owner.
    fresh_from: usize,
    /// Each host the loop's status first named in an enrollment of the shard, and whether the active volume held its
    /// live attach then.
    planned: Vec<(Host, bool)>,
    /// Each member whose restart or takeover of the shard holds, with the recovery its reports state.
    held: Vec<(usize, volumes::Held)>,
    handed: Vec<(usize, volumes::Held)>,
    /// Each incarnation of the production composition that ended `Exit::Held` on the cell, in the order they ended: its
    /// host, the run its statuses carry and the hold it left ([`Fleet::held_as_marked`]).
    held_ends: Vec<(Host, crate::host::Incarnation, volumes::Held)>,
    /// The rounds since the hosts started in which the end of a stall gave the device of the cell's volume back
    /// ([`Fleet::unstall`]).
    given_back: Vec<u64>,
    /// Each member's recovery attempts on the cell's volume since the member's host booted ([`Cell::attempt`]).
    attempts: Vec<(usize, u32)>,
    /// The recovery status of each host's owner process on the cell's volume since that host booted, as
    /// `host::recover` and `host::stand_by` marked it for the sequences the process ran ([`Cell::marked`]). A host
    /// whose process ran no sequence holds none.
    recovery: std::cell::RefCell<Vec<(Host, crate::failover::report::RecoveryStatus)>>,
    unheld: std::cell::RefCell<Vec<(Host, crate::host::link::Status)>>,
    hold: owners::Hold,
    displaced: Option<crate::storage::device::sim::Media>,
    recorded: Option<crate::storage::device::sim::Media>,
    refilled: u32,
}

/// How a scenario seeds one shard: with or without its named standby, and with a third attached host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seed {
    pub(crate) standby: bool,
    pub(crate) third: Option<usize>,
    /// Each seeded host's pair stands under its attach entry's key, as the zone loop's `end_attach` requires.
    pub(crate) keyed: bool,
    /// The volume holds an earlier build's format ([`earlier_format`]), and the record names the boot checkpoint when
    /// the first value is true and no checkpoint otherwise; when the second is true the volume keeps this build's
    /// format with both roots' version fields damaged in place of the earlier format.
    pub(crate) earlier: Option<(bool, bool)>,
    /// [`seeded_suffix`] writes one removal block and returns a suffix for the capturing session with
    /// `certified = start + 1`.
    pub(crate) suffix: Option<bool>,
    pub(crate) reach: records::Reach,
}

/// `seeded_suffix` writes a delta block for `a.named.session` to `a`'s media at `block_unit(region())`: the removal
/// of the last object `a`'s checkpoint captured. It returns the suffix that certifies the block, the object's
/// number and the block's device unit.
fn seeded_suffix(
    a: &crate::storage::warm_sim::TenureA,
    shard: crate::net::ownership::Shard,
) -> (crate::failover::records::Suffix, u8, u32) {
    use crate::storage::warm_sim::{block_unit, region, removal_of, suffix_block_on};
    let entry = a.entries.last().expect("a captured object");
    let n = (1..=u8::MAX).find(|&n| object_key(n) == entry.key);
    let start = region();
    let block = suffix_block_on(shard, a.named.session, start, &[removal_of(entry)]);
    let unit = block_unit(start);
    let at = unit as usize * crate::storage::IO_UNIT;
    a.media.borrow_mut()[at..at + crate::storage::IO_UNIT].copy_from_slice(&block);
    let suffix = crate::failover::records::Suffix {
        session: a.named.session,
        start,
        certified: start + 1,
        end: start + 1,
    };
    (suffix, n.expect("a published key"), unit)
}

/// Root slot A's whole root of encoding version `0x8003`, which a volume an earlier build formatted carries.
const EARLIER_ROOT: &[u8] = include_bytes!("../../sim/fixtures/root-empty-range.block");

/// Rewrites `media`, which a tenure wrote under the fixtures' records layout, as a volume an earlier build formatted
/// holds the same units: every unit from the activation unit to the prefix's end moves down to unit 0, so slot `k`
/// starts at unit `1 + k·S`, the prefix's last units read zero, and root A's `0x8003` root takes unit 0. With
/// `damaged`, the media keeps this build's format and both roots' version fields read `0x8003`, so neither root's crc
/// checks and neither slot holds a valid root of this build's version.
pub(crate) fn earlier_format(media: &crate::storage::device::sim::Media, damaged: bool) {
    let mut bytes = media.borrow_mut();
    if damaged {
        for slot in [0, crate::storage::IO_UNIT] {
            bytes[slot + 8] ^= 0x07;
        }
        return;
    }
    let from = crate::failover::records::ACTIVATION_UNIT as usize * crate::storage::IO_UNIT;
    let end = layout().units as usize * crate::storage::IO_UNIT;
    bytes.copy_within(from..end, 0);
    bytes[end - from..end].fill(0);
    bytes[..EARLIER_ROOT.len()].copy_from_slice(EARLIER_ROOT);
}

impl Cell {
    fn new(
        store: &Shared,
        routes: &Arc<ShardRoutes>,
        topology: &Topology,
        placement: Placement,
        (objects, seed): (u8, Seed),
    ) -> Self {
        let local = |member: usize| {
            let key = ((member as u64 + FIRST_KEY_EPOCH) << 32) | u64::from(placement.shard.get());
            let instance = topology.members[member].instance;
            bound_record(
                instance,
                placement.volume,
                key,
                member as u8 + FIRST_HOST_ID,
            )
        };
        let (owner, standby) = (
            topology.members[placement.owner].host,
            topology.members[placement.standby].host,
        );
        let (mut own, mut other) = (local(placement.owner), local(placement.standby));
        let mut third = (seed.third).map(|member| (member, local(member)));
        let a = tenure_a_on(placement.shard, objects, |n| content(n, first(n)));
        if let Some((_, damaged)) = seed.earlier {
            earlier_format(&a.media, damaged);
        }
        let cold = seed.earlier.is_some_and(|(warm, _)| !warm);
        let suffixed = seed.suffix.map(|_| seeded_suffix(&a, placement.shard));
        let unsuffixed = restart_tests::shard_record(4);
        let (cut, ancestry) = match suffixed {
            Some((suffix, ..)) => {
                let ancestry = crate::failover::records::Ancestry::new(&[suffix]);
                (suffix.start, ancestry.expect("one suffix"))
            }
            None => (unsuffixed.cut, unsuffixed.ancestry),
        };
        let record = ShardRecord {
            shard: placement.shard,
            active: placement.volume,
            owner,
            spare: None,
            checkpoint: (!cold).then_some(a.named),
            cut,
            ancestry,
            standby: seed.standby.then_some(standby),
            reach: seed.reach,
            label: (seed.reach != records::Reach::Shared)
                .then(|| crate::storage::volume_fixture::committed_label(&a.media)),
            ..unsuffixed
        };
        let mut successors = Vec::new();
        if seed.standby {
            successors.push((standby, other.pair()));
        }
        if let Some((member, record)) = &third {
            successors.push((topology.members[*member].host, record.pair()));
        }
        let mut volume = crate::storage::warm_sim::stating(VolumeRecord {
            layout: layout(),
            shard: Some(placement.shard),
            ..lineage_on(placement.volume, (owner, own.pair()), &successors)
        });
        // Each seeded attach binds its host's instance, as `Reconciler::record_standby` writes an entry
        // (BIND-AT-ATTACH).
        for event in &mut volume.events {
            event.instance = (topology.members.iter())
                .find(|member| member.host == event.host)
                .map(|member| member.instance);
        }
        // KEY-PER-ATTACH: each seeded host's pair stands under its own attach entry's key, as `enroll_standby` and
        // the owner's fresh activation write it, so the loop's `end_attach` can end any of them.
        let rekey = |volume: &mut VolumeRecord, member: usize| {
            let of = topology.members[member];
            let key = volume.attach_key(of.host).expect("a seeded attach's key");
            let keyed = bound_record(
                of.instance,
                placement.volume,
                key.encode(),
                member as u8 + FIRST_HOST_ID,
            );
            let attach = volume.live(of.host).expect("a seeded live attach");
            for recorded in volume.pairs.iter_mut() {
                if recorded.host == of.host && recorded.attach == attach {
                    recorded.pair = keyed.pair();
                }
            }
            keyed
        };
        if seed.keyed {
            own = rekey(&mut volume, placement.owner);
            if seed.standby {
                other = rekey(&mut volume, placement.standby);
            }
            if let Some((member, record)) = third.as_mut() {
                *record = rekey(&mut volume, *member);
            }
        }
        restart_tests::seed(store, record, volume);
        fence_page_zero_of(store, placement.shard, record.generation.get());
        let reservation = holds_registered(own.pair(), &[]);
        let held = (placement.shard, store.clone(), reservation);
        let mut world = World::assemble(a, held, Arc::clone(routes), |_| None);
        world.set_moving_clock(honest(0));
        if let Some((_, n, unit)) = suffixed {
            let (label, durable) = (first(n), true);
            world.events.push(super::Event::Evict { n, label, durable });
            if seed.suffix == Some(true) {
                world.corrupt(unit);
            }
        }
        Self {
            world,
            placement,
            reach: seed.reach,
            owner,
            standby,
            pair: own.pair(),
            local: Stored(Ok(own)),
            standby_pair: other.pair(),
            standby_local: Stored(Ok(other)),
            holder: placement.owner,
            acknowledged: false,
            invalidated: suffixed.iter().map(|&(_, n, _)| n).collect(),
            saturated: BTreeSet::new(),
            unsettled: Vec::new(),
            lost_at: None,
            pages: record.pages.get(),
            recoveries: Vec::new(),
            slot_reads: Vec::new(),
            stray_read: None,
            unserved: Vec::new(),
            looks: Vec::new(),
            charges: Vec::new(),
            blockers: Vec::new(),
            blocked: false,
            flip_requests: 0,
            void_requests: 0,
            asked: None,
            withdrawals: 0,
            reports: 0,
            duty_opened: 0,
            duty_exits: Vec::new(),
            lines: Vec::new(),
            waited: std::collections::BTreeMap::new(),
            waits: Vec::new(),
            starts: Vec::new(),
            wait_exits: Vec::new(),
            unmodeled_waits: Vec::new(),
            waiting: None,
            target_waits: None,
            fresh_from: 0,
            rerun_from: None,
            fenced: None,
            requested: Vec::new(),
            third: third.map(|(member, record)| (member, record.pair(), Stored(Ok(record)))),
            seeded_standby: seed.standby,
            enrolled: Vec::new(),
            blocker: None,
            device: volumes::Device::Up,
            device_holds: BTreeSet::new(),
            erroring: Vec::new(),
            errored: 0,
            paused: None,
            keeps: std::cell::Cell::new(false),
            published: std::cell::RefCell::default(),
            period_published: std::cell::Cell::new(false),
            supervised: std::cell::RefCell::default(),
            cold: false,
            dropped: false,
            cold_start_due: false,
            fresh_refused: false,
            fresh_unread: None,
            planned: Vec::new(),
            held: Vec::new(),
            handed: Vec::new(),
            held_ends: Vec::new(),
            given_back: Vec::new(),
            attempts: Vec::new(),
            recovery: std::cell::RefCell::default(),
            unheld: std::cell::RefCell::default(),
            hold: owners::Hold::default(),
            displaced: None,
            recorded: None,
            refilled: 0,
        }
    }

    /// The pair and local record of a host whose pair the volume record enrolls: the seeded owner, the seeded
    /// standby, the seeded third host, or a host that enrolled during the run. A cell on a replacement volume holds
    /// its hosts in the enrolled list alone.
    fn local_of(&self, member: usize) -> Option<(Pair, Stored)> {
        let found =
            |of: &(usize, Pair, Stored)| (of.0 == member).then(|| (of.1, Stored(of.2.0.clone())));
        if let Some(enrolled) = self.enrolled.iter().rev().find_map(found) {
            return Some(enrolled);
        }
        let (pair, local) = if member == self.placement.owner && !self.cold {
            (self.pair, &self.local)
        } else if member == self.placement.standby && self.seeded_standby {
            (self.standby_pair, &self.standby_local)
        } else {
            return self.third.as_ref().and_then(found);
        };
        Some((pair, Stored(local.0.clone())))
    }

    /// The members the seeded volume record holds a live attach of.
    fn attached(&self) -> Vec<usize> {
        let mut attached = vec![self.placement.owner];
        if self.seeded_standby {
            attached.push(self.placement.standby);
        }
        attached.extend(self.third.as_ref().map(|(member, ..)| *member));
        attached
    }

    /// Keeps `member`'s enrolled pair and local record for its takeover.
    fn enrolled(&mut self, member: usize, pair: Pair, local: Stored) {
        let kept = |(held, local): (Pair, Stored)| {
            held == pair && (local.0).is_ok_and(|record| record.pair() == held)
        };
        if !self.local_of(member).is_some_and(kept) {
            self.enrolled.push((member, pair, local));
        }
    }

    /// Counts one more recovery attempt of `member` on the cell's volume and returns the member's count since its
    /// host booted: one for each recovery of the member that served ([`Fleet::recovered`]) and one for each of its
    /// incarnations that held ([`Fleet::held`]), the count a report's recovery part carries for its writer's boot.
    /// The member's count ends when its host goes down, and every count ends when a replacement volume becomes the
    /// cell's volume.
    fn attempt(&mut self, member: usize) -> u32 {
        let at = (self.attempts.iter()).position(|(of, _)| *of == member);
        let at = at.unwrap_or_else(|| {
            self.attempts.push((member, 0));
            self.attempts.len() - 1
        });
        let count = &mut self.attempts[at].1;
        *count = count.saturating_add(1);
        *count
    }

    /// The recovery status of `host`'s owner process on the cell's volume, as the production composition last
    /// marked it: the status with no attempt until the process runs its first sequence. It restarts when the host
    /// goes down, as the status of a report writer's boot does, and when a replacement volume becomes the cell's.
    fn marked(&self, host: Host) -> crate::failover::report::RecoveryStatus {
        let recovery = self.recovery.borrow();
        let kept = recovery.iter().find(|(of, _)| *of == host);
        kept.map_or(
            crate::failover::report::RecoveryStatus::NO_ATTEMPT,
            |kept| kept.1,
        )
    }

    /// Returns `true` while the cell retains a recovery status that [`Cell::mark`] recorded for `host`'s owner
    /// process.
    fn started(&self, host: Host) -> bool {
        self.recovery.borrow().iter().any(|(of, _)| *of == host)
    }

    /// Each pair gives the read and write counts for one standby-wait view period, starting at `from`. A period
    /// whose index appears in `starts` contributes one fewer read if its read count is positive and one fewer
    /// write if its write count is positive.
    fn judged_waits(&self, from: usize) -> Vec<(u64, u64)> {
        let periods = self.waits.iter().enumerate().skip(from);
        periods
            .map(|(at, &(reads, writes))| match self.starts.contains(&at) {
                true => (reads.saturating_sub(1), writes.saturating_sub(1)),
                false => (reads, writes),
            })
            .collect()
    }

    /// Keeps `status` as the recovery status of `host`'s owner process: the value [`Cell::marked`] returned, after
    /// one `host::recover` or `host::stand_by` call marked it.
    fn mark(&self, host: Host, status: crate::failover::report::RecoveryStatus) {
        let mut recovery = self.recovery.borrow_mut();
        recovery.retain(|(of, _)| *of != host);
        recovery.push((host, status));
    }

    fn keep_unheld(&self, host: Host, status: Option<crate::host::link::Status>) {
        let mut unheld = self.unheld.borrow_mut();
        unheld.retain(|(of, _)| *of != host);
        unheld.extend(status.map(|status| (host, status)));
    }

    fn take_unheld(&self, host: Host) -> Option<crate::host::link::Status> {
        let mut unheld = self.unheld.borrow_mut();
        let at = unheld.iter().position(|(of, _)| *of == host)?;
        Some(unheld.swap_remove(at).1)
    }

    /// Accounts a refused restart, takeover or fresh activation that holds the shard: the check joins the cell's
    /// blockers, a flip request the refusal carried is counted, and the cell reads blocked.
    fn refuse(&mut self, check: String, flip: bool) {
        self.flip_requests += usize::from(flip);
        self.blockers.push(check);
        self.blocked = true;
    }

    /// The requests the store received on the shard's record, volume record, replacement receipt and coverage
    /// pages. Reading the counters sends no request.
    fn requests(&self, store: &Shared) -> u64 {
        let store = store.0.borrow();
        self.keys().map(|key| store.requests(&key)).sum()
    }

    /// Adds the requests of one view period of the shard's standby wait on the shard's records to `waited`.
    fn excuse(&mut self, counts: &owners::WaitCounts) {
        let keys: Vec<Key> = self.keys().collect();
        for key in keys {
            let requests = counts.on(&key);
            if requests > 0 {
                *self.waited.entry(key).or_default() += requests;
            }
        }
    }

    /// The key of the coverage page that holds object `n`, from the page count the seeded shard record declares.
    /// The cell holds that count, so the store's request counters stay as they were.
    fn page_key(&self, n: u8) -> Key {
        let pages = std::num::NonZeroU16::new(self.pages).expect("seeded coverage pages");
        let page = crate::storage::page_coverage::page_of(&object_key(n), pages);
        Key::Page(self.placement.shard, page)
    }

    /// The shard's record, volume record, replacement receipt and coverage pages.
    fn keys(&self) -> impl Iterator<Item = Key> {
        let shard = self.placement.shard;
        let pages = (0..self.pages).map(move |page| Key::Page(shard, page));
        [
            Key::Shard(shard),
            Key::Volume(self.placement.volume),
            Key::Replacement(shard),
        ]
        .into_iter()
        .chain(pages)
    }

    fn decoded(&self, item: &Item) -> ShardRecord {
        let record = ShardRecord::decode(&item.value).expect("a stored shard record");
        assert_eq!(record.shard, self.placement.shard, "a record under its key");
        record
    }

    /// Whether a tenure of the cell ended its duties at the planned exit.
    fn planned_exit(&self) -> bool {
        let planned = crate::host::Exit::Rerun(crate::host::Rerun::Planned);
        self.duty_exits.iter().any(|(_, exit, _)| *exit == planned)
    }

    /// Every committed version of the shard's record, oldest first, read without a store request.
    fn history(&self, store: &Shared) -> Vec<ShardRecord> {
        let store = store.0.borrow();
        let versions = store.versions(&Key::Shard(self.placement.shard));
        versions.iter().map(|item| self.decoded(item)).collect()
    }

    /// A settlement pass reads the shard record and its store version directly from committed history at
    /// `attempt.base`.
    fn committed_at(&self, store: &Shared, at: usize) -> Option<(ShardRecord, u64)> {
        let store = store.0.borrow();
        let item = store.versions(&Key::Shard(self.placement.shard)).get(at)?;
        Some((self.decoded(item), item.version.get()))
    }

    /// The store version of each committed version of the shard record, oldest first, in the order of
    /// [`Cell::history`].
    fn history_versions(&self, store: &Shared) -> Vec<u64> {
        let store = store.0.borrow();
        let versions = store.versions(&Key::Shard(self.placement.shard));
        versions.iter().map(|item| item.version.get()).collect()
    }

    /// Samples the record's latest version and the client's route without a store request.
    fn seen(&self, store: &Shared) -> Seen {
        let store = store.0.borrow();
        let current = store.current(&Key::Shard(self.placement.shard));
        let record = self.decoded(current.expect("a stored shard record"));
        Seen {
            named: (record.generation.get(), record.attempts, record.owner.get()),
            route: self.world.routes.route(self.placement.shard),
        }
    }

    pub(super) fn fenced_tenure(&self, tenure: Tenure, record: &ShardRecord) -> bool {
        super::fenced_at(&self.world.records, tenure, record, None).is_some()
    }

    pub(super) fn marked_tenure(&self, tenure: Tenure, record: &ShardRecord) -> bool {
        let own = (record.generation.get(), u64::from(record.attempts) * 2) == (tenure.g, tenure.a);
        let store = self.world.records.0.borrow();
        let item = store.current(&Key::Volume(record.active));
        let volume = item.and_then(|item| VolumeRecord::decode(&item.value).ok());
        own && volume.is_some_and(|volume| volume.marked(record.owner).is_some())
    }

    pub(super) fn look(&mut self, tenure: Tenure) {
        let active = self.record_read().active;
        let store = self.world.records.0.borrow();
        let stored = store.current(&Key::Volume(active));
        let version = stored.map_or(0, |item| item.version.get());
        drop(store);
        self.looks.push((tenure, active, version));
    }

    /// The shard's current record, read with no store request.
    pub(super) fn record_read(&self) -> ShardRecord {
        let store = self.world.records.0.borrow();
        let item = store
            .current(&Key::Shard(self.placement.shard))
            .expect("the shard's record");
        self.decoded(item)
    }

    /// Ends `serving`'s tenure in the cell's account: samples its device capture, counts a flip request its
    /// authority latched, settles the INVALIDATEs the tenure held and never acknowledged against the coverage pages
    /// committed under its fence and then against the removal records of its suffix on the media
    /// ([`Cell::settle_removed`]), adds the Reports the volume's table logged since the tenure started and, when
    /// `counted`, counts an authority that no longer reads `Serving`. A caller counts a tenure whose client session
    /// opened and that no fault deposed. A tenure whose duties named an exit closes uncounted at every caller,
    /// whatever `counted` reads: the close lists the exit, and `hosts::unscripted_exit` judges it. No device round of
    /// the tenure runs behind this close; a caller that drains the device behind it takes
    /// [`Cell::close_ahead_of_drain`].
    fn close(&mut self, serving: &Serving<'_>, counted: bool) {
        let uncovered = self.close_ahead_of_drain(serving, counted);
        self.settle_removed(serving.tenure, uncovered);
    }

    /// [`Cell::close`] for a tenure whose device a drain still runs, which can land a removal record that a
    /// successor's load reads: it reads no record and returns the object of each INVALIDATE that no coverage page
    /// settled. The caller hands them to [`Cell::settle_removed`] behind the drain.
    #[must_use = "an object that no page covers is settled behind the drain"]
    fn close_ahead_of_drain(&mut self, serving: &Serving<'_>, counted: bool) -> Vec<u8> {
        closed(&self.world, serving);
        let opened = (serving.duties.as_ref())
            .is_some_and(|d| d.open() == crate::host::duties::Open::Opened);
        self.duty_opened += u32::from(opened);
        if let Some(exit) = &serving.duty_exit {
            let record = self.record_read();
            let records = ExitRecords {
                named: serving.exit_seen.map(|(named, ..)| named),
                held_by_other: serving.exit_seen.is_some_and(|(_, other, ..)| other),
                version: serving.exit_seen.map(|(_, _, version, ..)| version),
                closed: (record.generation.get(), u64::from(record.attempts) * 2),
                roll_due: (serving.duties.as_ref()).is_some_and(|duties| duties.roll_due()),
                fenced: serving.exit_seen.and_then(|(_, _, _, fenced, ..)| fenced),
                withdrawal: (serving.exit_seen).and_then(|(_, _, _, _, withdrawal, _)| withdrawal),
                lapse_verified: serving.exit_seen.is_some_and(|(.., lapse)| lapse),
            };
            self.duty_exits
                .push((serving.tenure, exit.clone(), records));
        }
        if serving.recovery_line.is_some() {
            self.lines.push(serving.tenure);
        }
        let uncovered = self.settle_held(serving.tenure);
        self.reports += serving.registry.borrow().reports() - serving.reports_from;
        let authority = serving.owner.authority_report();
        ended::closed(serving, &authority);
        if let Some(target) = authority.flip {
            let own = serving.owner.tenure().target();
            let exit = serving.exit_seen.map(|seen| seen.0);
            self.count_flip(own, &serving.flips, exit, target, serving.detached());
        }
        let unnamed = serving.duty_exit.is_none();
        self.withdrawals += usize::from(counted && unnamed && authority.state != State::Serving);
        uncovered
    }

    fn count_flip(
        &mut self,
        own: Target,
        named: &[(Target, (u64, u64))],
        exit: Option<(u64, u64)>,
        closing: Target,
        detached: bool,
    ) {
        let record = self.record_read();
        let closed = (record.generation.get(), u64::from(record.attempts) * 2);
        let mut targets = named.iter().map(|(of, _)| *of).chain([closing]);
        let fenced = detached && targets.all(|of| of == own);
        let Tenure { g, a } = owners::tenure_at(own);
        let mut seen = named
            .iter()
            .map(|(_, seen)| *seen)
            .chain(exit)
            .chain([closed]);
        let left = !named.is_empty() && seen.all(|of| of != (g, a));
        match fenced && left {
            true => self.void_requests += 1,
            false => self.flip_requests += 1,
        }
    }

    /// Resolves each INVALIDATE `tenure` held and never acknowledged by the coverage pages. It took effect when a
    /// committed version of its page, read with no store request, carries `tenure`'s own fence, is a value the warm
    /// loader's coverage accepts for that page (its entries decode and each names a key of the page), and either holds
    /// an entry of the object's key or is saturated: the warm loader excludes version 0 of a key while any interval of
    /// the key is held (`Coverage::excludes`), and a saturated page excludes every key on it. A version the coverage
    /// refuses is no evidence. A later version, such as a successor's fence, does not hide an earlier one. Each object
    /// such a version excludes leaves the retained set, and the history records its INVALIDATE as unanswered and covered
    /// by the page: the page shows the exclusion, and no client read an acknowledgment. Returns the object of each
    /// INVALIDATE that no version covers, which the pages leave retained.
    fn settle_held(&mut self, tenure: Tenure) -> Vec<u8> {
        use crate::failover::records::CoveragePage;
        use crate::storage::page_coverage::{decode_entries, page_of};
        let mut uncovered = Vec::new();
        let (held, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.unsettled)
            .into_iter()
            .partition(|entry| entry.2 == tenure);
        self.unsettled = kept;
        let fence = degraded::fence_of(tenure);
        let pages = std::num::NonZeroU16::new(self.pages).expect("seeded coverage pages");
        for (n, page, _) in held {
            let Key::Page(_, index) = page else {
                continue;
            };
            let (mut covered, mut saturated) = (false, false);
            {
                let store = self.world.records.0.borrow();
                for item in store.versions(&page) {
                    let Ok(value) = CoveragePage::decode(&item.value) else {
                        continue;
                    };
                    let entries = decode_entries(&value.entries);
                    let on_page = entries.as_ref().is_some_and(|entries| {
                        (entries.iter()).all(|(of, _)| page_of(of, pages) == index)
                    });
                    if value.fence != fence || !on_page {
                        continue;
                    }
                    saturated |= value.saturated;
                    let key = object_key(n);
                    covered |= (entries.iter().flatten()).any(|(of, _)| *of == key);
                }
            }
            if !covered && !saturated {
                uncovered.push(n);
            }
            // The history holds the INVALIDATE of an object the world knows; the drawn cycles' fresh keys, which no
            // FILL published, leave no object to judge.
            let known = self.world.objects.iter().any(|object| object.n == n);
            let mut excluded = Vec::new();
            if (covered || saturated) && known {
                excluded.push(n);
            }
            if saturated {
                let on_page = (self.world.objects.iter()).map(|object| object.n);
                let on_page: Vec<u8> = on_page.filter(|&m| self.page_key(m) == page).collect();
                self.saturated.extend(&on_page);
                excluded.extend(on_page);
            }
            excluded.sort_unstable();
            excluded.dedup();
            for m in excluded {
                if self.invalidated.insert(m) {
                    self.world.events.push(super::Event::Unanswered {
                        n: m,
                        label: first(m),
                        tenure,
                        left: Some(super::Left::Covered),
                    });
                }
            }
        }
        uncovered
    }

    /// Resolves the INVALIDATEs of the objects `uncovered`, which `tenure` held and no coverage page covers
    /// ([`Cell::settle_held`]), by the removal records on the media: of all of them or of none. Where the tenure's suffix
    /// holds the record of an object's removal whole where a warm load reads it ([`removal`]), the load leaves the object
    /// out. Where that holds for every one of the objects, each leaves the retained set, and the history records its
    /// INVALIDATE as unanswered with its record. Where it fails for one, all stay retained. The caller runs no device round
    /// of the tenure behind this read.
    ///
    /// A run may pass only where each INVALIDATE that its tenure held left a fact that a later hit of the object would
    /// break. [`removal`] can give `None` for a record that a right load applies, such as one behind a valid pad. A set that
    /// asked for that object and left another out would pass a successor that stopped ahead of the record and served the
    /// object. So a right load that leaves out a part of the objects, or all of them where this read meets a part of the
    /// records, reads short too.
    ///
    /// The record names the entry that the first checkpoint captured. So an object that the history publishes more than
    /// once stays retained whatever the media holds, and it bars no other: a later entry whose INSERT is durable is the
    /// successor's to serve, and the set that asks for no object of its key would pass a successor that dropped it. A right
    /// load that finds the later INSERT not durable then reads short. An object that the history never published, a fresh
    /// key of the drawn cycles, is in no set and bars none either.
    fn settle_removed(&mut self, tenure: Tenure, uncovered: Vec<u8>) {
        let once = |&n: &u8| {
            let published = |event: &&super::Event| matches!(event, super::Event::Publish { n: of, .. } if *of == n);
            self.world.events.iter().filter(published).count() == 1
        };
        let removed = |n| removal(&self.world, tenure, n).map(|frozen| (n, frozen));
        let removed: Option<Vec<_>> = uncovered.into_iter().filter(once).map(removed).collect();
        for (n, frozen) in removed.into_iter().flatten() {
            if self.invalidated.insert(n) {
                self.world.events.push(super::Event::Unanswered {
                    n,
                    label: first(n),
                    tenure,
                    left: Some(super::Left::Removed { frozen }),
                });
            }
        }
    }

    /// Each checkpoint whose capture the World recorded, with the count of `Captured` rows under its cut, one row an
    /// entry of the checkpoint, and the landing the World recorded with the cut (`World::landings`): the store
    /// version the shard record stood at when the units of the checkpoint's slot last took new bytes.
    fn captures(
        &self,
    ) -> Vec<(
        crate::failover::records::NamedCheckpoint,
        usize,
        Option<u64>,
    )> {
        use super::Event;
        let rows = |cut| {
            let captured =
                |event: &&Event| matches!(event, Event::Captured { cut: of, .. } if *of == cut);
            self.world.events.iter().filter(captured).count()
        };
        let landed = |cut| {
            let landings = self.world.landings.iter();
            let landing = landings.into_iter().find(|(of, _)| *of == cut);
            landing.map(|&(_, at)| at)
        };
        let recorded = self.world.cuts.iter();
        recorded
            .map(|&(named, cut)| (named, rows(cut), landed(cut)))
            .collect()
    }

    /// `opened` returns one row for each recorded capture whose publisher activated from a recorded cut and whose
    /// capture precedes the first subsequent `Publish`, `Invalidate` or `Evict` event, or `Unanswered` one that left an
    /// exclusion on a coverage page or a removal record, if any. An INVALIDATE that left neither takes no entry out, so the
    /// capture behind it owes what it would owe without it.
    ///
    /// An entry is an object under its label, with the version it was captured at. The restored checkpoint's entries are
    /// its own rows and each fill that the history joins to it, and the new one's are its own rows alone. These hold of
    /// them, and the run fails where one does not, or where the history cannot tell:
    ///
    /// - An entry that the new one lacks has a publication ahead of the activation and one of two grounds. A row tells of
    ///   an INVALIDATE of its object, and the coverage page that the load read excludes its version
    ///   ([`Cell::page_excludes`]). Or, behind its last publication, a removal of its label stands whole in the suffix that
    ///   the load replayed: one that [`Cell::settle_removed`] read for the restored checkpoint's publisher or a later
    ///   tenure, or one that the cell was seeded with.
    /// - An entry of the new one has a publication ahead of the activation, no ground, and no INVALIDATE of its object behind
    ///   that publication. The new one's entries are those that the load restored.
    /// - The numbers fit: the entries that both hold, one for each object that an INVALIDATE ended and the load leaves out,
    ///   and those that a removal record alone accounts for are as many as the restored one's.
    /// - Where a fill published ahead of the activation stands in neither, and its journal block may have reached the media,
    ///   the load may have lost it. The numbers then fit with each row of the new one, a fill joined to it later too, and
    ///   with no removal record counted.
    ///
    /// An entry beyond the restored ones that the load brought back is no fault here: the history oracle judges whether
    /// the restored checkpoint owed it.
    fn opened(&self) -> Vec<Opened> {
        use super::{Event, Left};
        let events = &self.world.events;
        let mut rows = Vec::new();
        for &(named, cut) in &self.world.cuts {
            let publisher = super::tenure_of(named.session);
            let recorded = |event: &Event| matches!(event, Event::Cut { cut: of } if *of == cut);
            let Some(at) = events.iter().position(recorded) else {
                continue;
            };
            let activation = |event: &Event| matches!(event, Event::Activate { tenure, .. } if *tenure == publisher);
            let Some(activated) = events[..at].iter().rposition(activation) else {
                continue;
            };
            let Event::Activate {
                cut: Some(source), ..
            } = &events[activated]
            else {
                continue;
            };
            let source = *source;
            let Some(&(restored, _)) = self.world.cuts.iter().find(|(_, of)| *of == source) else {
                continue;
            };
            let change = |event: &Event| match event {
                Event::Publish { .. } | Event::Invalidate { .. } | Event::Evict { .. } => true,
                Event::Unanswered { left, .. } => {
                    use super::Left::{Covered, Removed};
                    matches!(left, Some(Covered | Removed { .. }))
                }
                _ => false,
            };
            if events[activated..at].iter().any(change) {
                continue;
            }
            // A checkpoint's own row names its row unit beside the payload's. A joined fill's names the payload's unit
            // twice.
            let entries = |of, joined: bool| {
                let entry = move |event: &Event| match event {
                    Event::Captured {
                        n,
                        label,
                        units: (row, payload),
                        cut,
                        version,
                    } if *cut == of && (joined || row != payload) => Some((*n, *label, *version)),
                    _ => None,
                };
                events.iter().filter_map(entry).collect::<Vec<_>>()
            };
            let (held, own) = (entries(source, true), entries(cut, false));
            let lacking = held.iter().copied().filter(|entry| !own.contains(entry));
            let lacked: Vec<_> = lacking.collect();
            let ahead = &events[..activated];
            let stands = |of: &[(u8, _, u64)], n: u8, label| {
                of.iter().any(|entry| (entry.0, entry.1) == (n, label))
            };
            let published = |n: u8, label| {
                let row = |event: &Event| matches!(event, Event::Publish { n: of, label: under, .. } if (*of, *under) == (n, label));
                ahead.iter().rposition(row)
            };
            let ended = |rows: &[Event], n: u8| {
                let row = |event: &Event| match event {
                    Event::Invalidate { n: of, .. } => *of == n,
                    Event::Unanswered { n: of, left, .. } => {
                        *of == n && *left == Some(Left::Covered)
                    }
                    _ => false,
                };
                rows.iter().any(row)
            };
            let left_out = |n: u8| ended(ahead, n) && self.excludes(publisher, n);
            let grounded = |&(n, label, version): &_| {
                let names = |of: &u8, under: &_| (*of, *under) == (n, label);
                let removed = |event: &Event| {
                    matches!(event, Event::Unanswered { n, label, tenure, left: Some(Left::Removed { .. }) }
                        if names(n, label) && *tenure >= tenure_of(restored.session))
                        || matches!(event, Event::Evict { n, label, durable: true }
                        if names(n, label) && source == super::CUT)
                };
                published(n, label).is_some_and(|from| {
                    (left_out(n) && self.page_excludes(publisher, n, version))
                        || ahead[from..].iter().any(removed)
                })
            };
            let live = |entry: &(u8, _, u64)| {
                let from = published(entry.0, entry.1);
                !grounded(entry) && from.is_some_and(|from| !ended(&ahead[from..], entry.0))
            };
            let loaded: Vec<_> = (events[activated..at].iter())
                .filter_map(|event| match event {
                    Event::Restore {
                        n, label, tenure, ..
                    } if *tenure == publisher => Some((*n, *label)),
                    _ => None,
                })
                .collect();
            let in_both = loaded.iter().all(|&(n, label)| stands(&own, n, label));
            let whole = in_both && loaded.len() == own.len();
            let sound = lacked.iter().all(grounded) && own.iter().all(live) && whole;
            // A suffix block that reads zero was never written. A replacement volume's blocks tell nothing of a fill
            // on the volume it replaced.
            let replaced = events
                .iter()
                .any(|event| matches!(event, Event::VolumeLost));
            let unwritten = |n: u8, tenure: Option<Tenure>| {
                let journaled = self.world.journaled.iter();
                let mut blocks = (journaled.filter(|(of, m, _)| (Some(*of), *m) == (tenure, n)))
                    .map(|&(.., lsn)| self.world.unit(crate::storage::warm_sim::block_unit(lsn)))
                    .peekable();
                !replaced
                    && blocks.peek().is_some()
                    && blocks.all(|block| block.iter().all(|&byte| byte == 0))
            };
            let missing = |event: &Event| {
                matches!(event, Event::Publish { n, label, tenure }
                if !stands(&held, *n, *label) && !stands(&own, *n, *label) && !unwritten(*n, *tenure))
            };
            let objects = self.world.objects.iter().map(|object| object.n);
            let ended = objects
                .filter(|&n| held.iter().any(|entry| entry.0 == n) && left_out(n))
                .count();
            let fit = match ahead.iter().any(missing) {
                true => ended != 0 && entries(cut, true).len() + ended == held.len(),
                false => {
                    let kept = own.iter().filter(|entry| held.contains(entry)).count();
                    let removed = lacked.iter().filter(|entry| !left_out(entry.0)).count();
                    kept + ended + removed == held.len()
                }
            };
            let omitted = match sound && fit {
                true => lacked.len(),
                false => 0,
            };
            rows.push(Opened {
                shard: self.placement.shard,
                restored,
                named,
                omitted: u32::try_from(omitted).unwrap_or(u32::MAX),
            });
        }
        rows
    }

    /// Whether the coverage page of object `n` as `tenure`'s load read it, the page's first version under the tenure's
    /// fence, excludes `version` of the object: it is saturated, or it holds an interval of the key that contains the
    /// version, and any interval of the key for version 0.
    fn page_excludes(&self, tenure: Tenure, n: u8, version: u64) -> bool {
        use crate::storage::{CacheVersion, page_coverage::decode_entries};
        let store = self.world.records.0.borrow();
        let pages = store.versions(&self.page_key(n)).iter();
        let mut pages = pages.filter_map(|item| records::CoveragePage::decode(&item.value).ok());
        let read = pages.find(|page| page.fence == degraded::fence_of(tenure));
        read.is_some_and(|page| {
            let held = decode_entries(&page.entries).unwrap_or_default();
            let mut held = held.iter().filter(|(key, _)| *key == object_key(n));
            page.saturated || held.any(|(_, of)| version == 0 || of.contains(CacheVersion(version)))
        })
    }

    /// The recoveries the history oracle accounts for. A cold activation on a replacement volume names no cut, so
    /// the oracle holds no account of its tenure, and its sweep counts no object eligible.
    fn warm(&self) -> Vec<Recovered> {
        let cold = |r: &Recovered| {
            (self.cold || (self.dropped && !self.activated_warm(r.tenure)))
                && r.sweep.is_some_and(|(eligible, _)| eligible == 0)
        };
        (self.recoveries.iter())
            .filter(|r| !cold(r))
            .copied()
            .collect()
    }

    /// Whether the cut `tenure`'s activation names captured object `n`: the World holds a `Captured` row of `n` under
    /// that cut. An activation from no cut captured nothing.
    fn activated_capture(&self, tenure: Tenure, n: u8) -> bool {
        self.captured_version(tenure, n).is_some()
    }

    fn captured_version(&self, tenure: Tenure, n: u8) -> Option<u64> {
        use super::Event;
        let cut = self.activated_cut(tenure)?;
        self.world.events.iter().find_map(|event| match event {
            Event::Captured {
                n: of,
                cut: under,
                version,
                ..
            } if (*of, *under) == (n, cut) => Some(*version),
            _ => None,
        })
    }

    fn excludes(&self, tenure: Tenure, n: u8) -> bool {
        if self.saturated.contains(&n) || !self.invalidated.contains(&n) {
            return self.saturated.contains(&n);
        }
        let version = self.captured_version(tenure, n).unwrap_or_default();
        version == 0 || super::interval().contains(crate::storage::CacheVersion(version))
    }

    fn activated_cut(&self, tenure: Tenure) -> Option<crate::oracle::CutId> {
        use super::Event;
        let activated = self
            .world
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::Activate { tenure: of, cut } if *of == tenure => Some(*cut),
                _ => None,
            });
        activated.flatten()
    }

    fn activated_warm(&self, tenure: Tenure) -> bool {
        self.activated_cut(tenure).is_some()
    }

    /// The history oracle's judgment of the shard. A passing history must also account, for each swept recovery,
    /// one activation at that tenure whose members are the objects its sweep counted eligible, every one served
    /// and none excused. A history that passes both is violated when the World observed a published cut whose
    /// entries are not the entries live at its walk ([`oracles::OFF_WALK`]): a recovery restores the cut the store
    /// names, so a cut that leaves out a live entry loses that entry at the next host loss, whichever tenure
    /// loads it.
    fn judged(&self) -> Judged {
        self.judgment().0
    }

    /// [`Cell::judged`] beside the accounts of a history that passes, and beside none for another.
    fn judgment(&self) -> (Judged, Vec<Preserved>) {
        if let Some(rule) = stopped_tests::broken(&self.world, self.asked) {
            return (Judged::Violated(rule), Vec::new());
        }
        let failed = match self.world.judged() {
            Ok(accounts) if accounted(&accounts, &self.warm()) => match self.world.off_walk[..] {
                [] => return (Judged::Passed, accounts),
                _ => Judged::Violated(oracles::OFF_WALK),
            },
            Ok(_) => Judged::Violated(oracles::ACCOUNT),
            Err(verdict) => match verdict.violated() {
                Some((_, NEVER_SERVED)) => Judged::Unserved(NEVER_SERVED),
                Some((_, rule)) => Judged::Violated(rule),
                None => Judged::Undecided,
            },
        };
        (failed, Vec::new())
    }
}

/// Whether a recovery after the first loaded the seeded checkpoint: the record version that first names the
/// recovery's tenure, its bump, names the checkpoint the recovery loads.
fn restored_a_suffix(history: &[ShardRecord], recoveries: &[Recovered]) -> bool {
    let Some(seed) = history.first() else {
        return false;
    };
    recoveries.iter().skip(1).any(|recovered| {
        first_naming(history, recovered.tenure)
            .is_some_and(|bump| bump.checkpoint == seed.checkpoint)
    })
}

/// A tenure loads the checkpoint named by its first matching `ShardRecord`, or starts cold where that record names
/// none.
fn first_naming(history: &[ShardRecord], tenure: Tenure) -> Option<&ShardRecord> {
    let named = |record: &&ShardRecord| {
        (record.generation.get(), u64::from(record.attempts) * 2) == (tenure.g, tenure.a)
    };
    history.iter().find(named)
}

fn accounted(accounts: &[Preserved], recoveries: &[Recovered]) -> bool {
    let whole = |account: &Preserved, eligible: u32| {
        account.members == eligible
            && account.served == account.members
            && account.excused.is_empty()
    };
    let swept = recoveries
        .iter()
        .filter_map(|r| r.sweep.map(|(eligible, _)| (r, eligible)));
    swept.into_iter().all(|(recovered, eligible)| {
        let account = accounts.iter().find(|a| a.tenure == recovered.tenure);
        account.is_some_and(|account| whole(account, eligible))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// A GET to a shard that serves through another shard's recovery.
    Neighbour,
    /// A GET at a takeover's load start to a shard of the loading host that a loss took and a takeover restored;
    /// no watch covers such a shard.
    Beside,
    Sweep,
    /// A GET of the serving phase of an owner-fault scenario (`degraded::ServingLog`).
    Degraded,
    /// A GET of the drawn cycles' background workload (`cycles::Work`).
    Background,
}

pub(super) struct Flight {
    at: usize,
    purpose: Purpose,
    taken: bool,
    excused: bool,
    pages: Vec<usize>,
    /// The open loss whose watch drew the GET, for a neighbour GET of the host loop (`Fleet::watching`).
    loss: Option<usize>,
    get: GetRecord,
}

/// `PausedTenure` tracks a tenure from a pause of its host until the tenure renews its Report window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PausedTenure {
    tenure: Tenure,
    host: Host,
    stopped: u64,
    resumed: Option<u64>,
    /// `ran` counts the rounds that the host ran since the first resume after the tenure's last renewal. Its value is
    /// `None` until that resume.
    ran: Option<u64>,
    on_time: bool,
    open: bool,
    attached: bool,
    /// `lapsed` records whether the host pause ended the tenure's Report window.
    lapsed: bool,
    ended: bool,
}

#[derive(Clone, Copy, Default)]
struct Got {
    served: bool,
    missing: bool,
    whole: bool,
    failed: bool,
}

impl PausedTenure {
    fn resume(&mut self, round: u64) {
        let outlived = (round - self.stopped + 1) * ROUND_US >= WINDOW;
        if (self.ran).is_none_or(|ran| outlived && ran < RENEW_ROUNDS) {
            self.ran = Some(0);
        }
        self.resumed = Some(round);
    }

    fn renews(&self) -> bool {
        self.ran.is_none_or(|ran| ran <= RENEW_ROUNDS)
    }
}

impl Flight {
    fn whole(&self) -> bool {
        let n = self.get.n;
        let mut labels = self.get.labels.iter();
        labels.any(|&label| self.get.bytes == content(n, label))
    }
}

/// One shard that served when an episode's owner crashed, as sampled at the crash.
struct Sampled {
    at: usize,
    requests: u64,
    seen: Seen,
    /// The round of the sample, and the requests the shard's serving duties made on its records by then.
    round: u64,
    duty: oracles::Views,
    /// At the sample, `holder` names the host that holds the shard and `deposed` counts the shard's deposed tenures
    /// with running duties.
    holder: Option<Host>,
    deposed: u64,
    /// The view periods of the shard's standby wait by then.
    waits: usize,
}

/// One GET drawn for an episode: the down round it goes out in, its target cell and its object.
struct Due {
    round: u64,
    at: usize,
    n: u8,
}

/// The clear the clock-clear script plants behind a cold fallback that holds on its load's cause: a read of
/// `shard`'s record through `client` and a drop of the checkpoint it names, conditioned on that read and on
/// `session`, the refusing tenure's. The result is `Dropped` on success, `Refused` on a store error and `Kept` for
/// a record that names no checkpoint.
fn clear_behind_hold<S, L>(
    client: &mut crate::storage::store::Client<S, L>,
    shard: crate::net::ownership::Shard,
    session: &crate::storage::Session,
) -> crate::host::fallback::Fallback
where
    S: Store,
    L: crate::storage::store::WatermarkLog,
{
    use crate::host::fallback::Fallback;
    let read = match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => read,
        Err(error) => return Fallback::Refused(error),
    };
    let Some(named) = read.value().checkpoint else {
        return Fallback::Kept;
    };
    match client.drop_checkpoint(&read, session, named) {
        Ok(dropped) => Fallback::Dropped(Box::new(dropped)),
        Err(error) => Fallback::Refused(error),
    }
}

/// What [`settle_short`] settles a bring-up with beside its tenure: the exit its last turn ended short of `Live`
/// with, the holder and the run its final status names, the volume's link on the holder's host, whose cell
/// takes that status, and the shard the clock-clear script selects, if it selects this bring-up's.
struct Short {
    exit: crate::host::Exit,
    holder: crate::failover::poll::Holder,
    run: crate::host::link::Run,
    wire: std::rc::Rc<supervised::Wire>,
    planted: Option<crate::net::ownership::Shard>,
}

/// Settles the bring-up of `serving`, which ended short of `Live`, as the incarnation's driver settles it:
/// `serve::ended_short` builds the bring-up's value from the owner its last turn left and that turn's exit, and
/// [`host::incarnation::settle`](crate::host::incarnation::settle) runs its one cold fallback through `client`,
/// hands its final status over to the volume's status cell on its host and releases the owner down to its driver
/// inside
/// [`TEARDOWN_ROUNDS`], on the tenure's release clock (`release_clock`), as `Serving::tear_down` does. A held
/// final status that either hand-over published, the one at the bring-up's end or the one behind a fallback
/// that did not commit, stands in that cell for the host's agent ([`Fleet::announced`]). The
/// release drains the device behind the cell's close, so the capture's overflow is sampled once more behind it,
/// with a deposed tenure's last `Commands` step, as `Serving::tear_down` samples them behind its drain. Returns
/// what the fallback came to.
///
/// `serve::ended_short` dates the recovery part of a held final status at the reading it is given. The product
/// gives the last reading the rise's turns took of their clock (`host::serve::bring_up`): an earlier turn's, or
/// zero on a first turn, where the short turn ended ahead of its read, as a turn that ends on a label with no
/// enrolled record or on a held-back first format does. The fleet gives the reading of the tenure's clock at
/// this call, which is the time of the last round that stepped the tenure or that its paused host's clock ran
/// through (`Serving::pause`), so an entry's recovery age can read
/// greater by the rounds between those two readings. A round that steps the tenure between its short turn and
/// this call polls the owner as well (`Serving::turn_owner`), so the final status and the fallback's verdict
/// are built from the owner as the last such round left it.
///
/// Where the clock-clear script selects the bring-up's shard and the bring-up's verdict holds on its load's cause,
/// the planted clear ([`clear_behind_hold`]) runs ahead of the fallback, while the custody holds the owner whose
/// session conditions it, and its result stands for the fallback's: a fallback that holds issues no store
/// request, so the clear's read and write are the bring-up's only ones in either order.
///
/// # Panics
///
/// When the fallback unwinds, when the release issues a medium command, which no ownership step would sample,
/// and when the fallback under a planted clear came to another result than its hold. When the settlement ends
/// with another exit than the bring-up's, which is `Rerun(Unwound)` behind an unwind of the verdict or of the
/// release, when the release leaves its custody short of the driver, and when the settlement returns its final
/// status unpublished. `serve::ended_short` contains an unwind of the verdict, and `settle` contains an unwind
/// of the fallback and one of the release's last driver call: the fleet fails each here, outside those
/// boundaries, as it fails an incarnation whose sequence unwound, so no run credits a release that did not
/// reach the driver and no supervisor reads another exit than the settled one.
fn settle_short<S, L>(
    serving: Serving<'_>,
    short: Short,
    (client, recovery): (
        &mut crate::storage::store::Client<S, L>,
        &mut crate::failover::report::RecoveryStatus,
    ),
) -> crate::host::fallback::Fallback
where
    S: Store,
    L: crate::storage::store::WatermarkLog,
{
    use crate::host::fallback::{Fallback, Held, Verdict as Decision};
    use crate::host::incarnation::{Fell, settle};
    use crate::host::serve::{Custody, Handover, ended_short};
    let Short {
        exit,
        holder,
        run,
        wire,
        planted,
    } = short;
    let deposed = serving.deposed();
    let fenced = serving.fenced(deposed);
    let shard = serving.shard;
    let Serving {
        owner,
        control,
        mut conflicted,
        steps,
        now,
        tenure,
        turn,
        restores,
        ..
    } = serving;
    let gate = crate::host::HostGate::qualified();
    let status = &wire.link.status;
    let tries = supervised::HAND_OVER_TRIES;
    let mut sink = std::io::sink();
    let handover = Handover {
        holder,
        shard,
        run,
        ended: None,
        status,
        recovery: *recovery,
        tries: tries.get(),
        sink: &mut sink,
    };
    let unbrought = ended_short(owner, exit.clone(), handover, now.get());
    let holds = unbrought.verdict() == Some(Decision::Hold(Held::Cause));
    let cleared = match (&unbrought.custody, planted) {
        (Custody::Owner(owner), Some(shard)) if holds => {
            Some(clear_behind_hold(client, shard, owner.tenure()))
        }
        _ => None,
    };
    let accepted = accepted_by(&control);
    let clock = release_clock((&now, &control), &mut conflicted, turn, fenced);
    let bounded = (clock, TEARDOWN_ROUNDS * ROUND_US);
    let settled = settle(
        &gate,
        unbrought,
        client,
        restores,
        recovery,
        (status, tries),
        bounded,
    );
    assert_eq!(
        accepted_by(&control),
        accepted,
        "the release of a bring-up short of `Live` issued a medium command"
    );
    // A command the device accepted ahead of the release can complete inside its drain: the ownership monitor
    // judges a deposed tenure's successes there, and a capture that passed its bound there reads truncated.
    if deposed {
        commands_step(&steps, &control, tenure, deposed);
    }
    sample_overflow(&steps, &control);
    let fallback = match settled.fallback {
        Fell::Back(fallback) => fallback,
        Fell::Unwound => panic!("the cold fallback unwound"),
    };
    assert_eq!(
        settled.exit, exit,
        "the settlement of a bring-up short of `Live` ended with another exit than the bring-up's"
    );
    assert!(
        matches!(settled.held, crate::host::incarnation::Held::Driver { .. }),
        "the settlement of a bring-up short of `Live` left its custody short of the driver"
    );
    // The fleet takes the volume's cell on this thread alone, so no publish try of the settlement finds it held.
    assert!(
        settled.unpublished.is_none(),
        "the volume's cell refused the final status of a bring-up short of `Live` on every try"
    );
    match cleared {
        Some(cleared) => {
            assert_eq!(fallback, Fallback::Held(Held::Cause));
            cleared
        }
        None => fallback,
    }
}

struct Attempt {
    at: usize,
    member: usize,
    base: usize,
    named: ShardRecord,
    tenure: Tenure,
    restores: Option<crate::failover::records::NamedCheckpoint>,
    cause: Option<crate::storage::LoadCause>,
    sent: std::ops::RangeInclusive<u64>,
}

/// A crash episode from the crash on. `dropped` tells whether a live tenure was dropped.
struct Episode {
    dropped: bool,
    before: Vec<Sampled>,
    due: Vec<Due>,
}

struct Settled {
    at: usize,
    round: u64,
    served: bool,
    inside: bool,
    beside: bool,
    /// The open loss whose watch drew the GET, as its flight carried it.
    loss: Option<usize>,
}

struct Fleet<'c> {
    config: &'c Config,
    store: Shared,
    topology: Topology,
    cells: Vec<Cell>,
    round: u64,
    wait: u32,
    flights: Vec<Flight>,
    /// The exact-byte GETs of the sweep in progress.
    swept: u32,
    swept_missing: u32,
    swept_failed: u32,
    /// The sweep snapshots `swept_whole` before sending each GET for `n`. `stale_hit` counts a stale hit when `n`
    /// is invalidated and `swept_whole` exceeds that snapshot.
    swept_whole: u32,
    neighbours: Vec<Settled>,
    /// Open from a crash that dropped a tenure until the recovering tenure's client session is active or its
    /// recovery ends without one.
    window: bool,
    /// The cell whose restarted tenure has not yet an active client session.
    recovering: Option<usize>,
    /// Each entry pairs a watch with its first and last fleet rounds.
    watched: Vec<(Watched, (u64, u64))>,
    /// Each entry identifies a volume fault by shard, start round, and optional end round.
    volume_faults: Vec<(u32, u64, Option<u64>)>,
    activations: Vec<(usize, Tenure, Host, BringUp)>,
    crashes: u32,
    reconciled: Reconciled,
    planted: bool,
    /// Each distinct read of a cell's volume record through [`Fleet::volume_now`], and whether the
    /// `UncommittedPairs` plant altered one of them.
    volume_reads: std::cell::RefCell<Vec<oracles::PairRead>>,
    uncommitted: std::cell::Cell<bool>,
    /// The volume-record commits in the store once every cell is seeded.
    seeded_volumes: usize,
    /// The volume-record commits of the owner fences `Fleet::take_over` runs for a zone with no zone double.
    fence_commits: usize,
    hosts: Vec<HostActor>,
    faults: Faults,
    log: HostLog,
    /// The blocker of each takeover whose own period was refused and ended its process for a rerun
    /// (`Rerun::Takeover`), with the index of its row in [`HostLog::takeovers`], in the order the fleet logged the
    /// rows. The row's `refused` reads `None` once the next incarnation acquired a tenure, and this list keeps the
    /// blocker that period named. It stands beside the host log and in no report, so no report line and no digest
    /// reads it: a case reads it inside its run.
    takeover_blockers: Vec<(usize, String)>,
    nominated: VecDeque<(
        usize,
        crate::failover::records::VolumeId,
        crate::failover::detect::host::Revalidated,
        u64,
    )>,
    retries: std::collections::BTreeSet<(usize, usize)>,
    roleless: std::collections::BTreeSet<(usize, usize)>,
    /// Per probe request, by requester, suspect and issue time, whether a reply read ALIVE and whether one read DEAD.
    readings: std::collections::BTreeMap<(u64, u64, u64), (bool, bool)>,
    /// Each host's prepared probe key, by host, which the fleet opens probe replies under.
    probe_keys: std::collections::BTreeMap<u64, crate::failover::detect::probe::Keyed>,
    /// Each host's heartbeat key, by host, which the fleet authenticates heartbeats under.
    beat_keys: std::collections::BTreeMap<u64, crate::failover::detect::beat::BeatKey>,
    /// Zone numbers key the host projections.
    directories: std::collections::BTreeMap<
        u16,
        crate::failover::zone_loop::directory::Directory<
            crate::failover::zone_loop::directory::HostProjection,
        >,
    >,
    losses: Vec<Loss>,
    host_start: u64,
    reader: crate::failover::report::Reader,
    /// Each `live` slot past the cells holds a deposed tenure: its cell and its host.
    deposed: Vec<(usize, usize)>,
    /// The child that runs each deposed tenure, by the tenure's index in `deposed`: the handle its
    /// supervisor's core gave it at its start ([`Fleet::depose`]). A slot a case lists by hand keeps none.
    deposed_children: std::collections::BTreeMap<usize, crate::host::link::Incarnation>,
    /// Each resumed host and the round it resumed in.
    resumed: Vec<(usize, u64)>,
    reconcilers: Vec<ReconcilerActor>,
    recon: ReconLog,
    /// Each member's largest role count a reconciler scenario's samples read.
    peak_roles: Vec<u32>,
    /// The commits the last reconciler actuation made to s0's receipt and shard record and to volume records created
    /// in the run, which a replacement crash-table cell's step writes.
    step_commits: usize,
    /// One zone double per zone of a fleet whose reconcilers run, in zone order: instance and attachment listings,
    /// attach requests and the hosts' sealed reports.
    zones: Vec<crate::failover::zone_loop::tests::world::World>,
    /// The attachment listings the serving duties' control plane reads, which [`Fleet::publish_listings`] refreshes.
    listings: plane::Listings,
    /// The run's decisions while the hosts run, which the reconcilers' rounds draw from.
    draws: Option<Draws>,
    draw_refusal: Option<Refusal>,
    /// The store requests of the reconcilers and of the hosts' enrollments, by key.
    tallied: std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<Key, u64>>>,
    /// The record reads of the hosts' agents (`Fleet::read_record`): each host's reads of its zone's shard records at
    /// its boot and resume and the zone's rereads after a load, by key, which the untouched-shard check counts apart
    /// as record views.
    viewed: std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<Key, u64>>>,
    /// The bring-ups in progress in a host scenario, in the order they started ([`owners::Rise`]).
    rises: Vec<owners::Rise>,
    /// The incarnation [`Fleet::restart_rising`] logged for the bring-up its caller queues next: the cell, the
    /// incarnation's place in the log, the rounds a latency window charged its requests and the rounds its bring-up
    /// waited. [`Fleet::queue_rise`] takes it for that cell, so no bring-up queued later reads it.
    restart_logged: Option<(usize, usize, u64, u64)>,
    /// The logged incarnations whose tenure's bring-up is in progress: the cell and the tenure of that bring-up,
    /// which key the entry ([`Fleet::restart_queued`]), the incarnation's place in the log, the rounds a latency
    /// window charged its requests and the rounds its bring-up waited. The end of a bring-up reads the entry of its
    /// own cell and tenure ([`Fleet::restart_risen`]), whichever other bring-up of the cell ended before it.
    restart_rises: Vec<((usize, Tenure), usize, u64, u64)>,
    /// The first value each read through an owner process's store returned since the last incarnation began
    /// ([`Fleet::restart_start`]): `owners::Returning` over every owner-process client keeps it, and
    /// [`Fleet::restart_close`] logs the shard record the incarnation's own reads received.
    owner_replies: std::rc::Rc<std::cell::RefCell<owners::Returned>>,
    /// The store version each key's last write through an owner process's store committed at, as the store's reply
    /// carried it, since the last incarnation began: `owners::Returning` keeps it beside `owner_replies`, and
    /// [`Fleet::restart_close`] logs the version the incarnation's own write of its shard record committed at.
    owner_writes: std::rc::Rc<std::cell::RefCell<owners::Written>>,
    /// Each open loss, by its id, and a cell it stopped watching: a later loss took the cell, or the cell's tenure
    /// ended while the loss watched it.
    released: BTreeSet<(usize, usize)>,
    /// The id the next open loss of the host loop takes.
    loss_seq: usize,
    /// The open loss whose drawn GET is being sent, which the GET's flight carries.
    watching: Option<usize>,
    raced: reconcile::Raced,
    /// The slot-moved case's witness, which the census read hook of loop 0 writes once its move committed.
    moved: std::rc::Rc<std::cell::RefCell<Option<(u32, u64, u64)>>>,
    /// What the write hook of the standby-across-flip case released, until `Fleet::crossed_back` takes it.
    crossing: reconcile::Released,
    /// Reconciler 1's survey of the round, queued for the race inside reconciler 0's census read, and what the tick
    /// of the survey the race took logs of its plan.
    race_queue: Option<crate::failover::zone_loop::plan::Survey>,
    race_logged: Option<degraded::Logged>,
    volumes: volumes::VolumeLog,
    /// The cells whose stall cleared and whose named owner is due its restart.
    restarts: VecDeque<usize>,
    /// The cells whose holder's host was lost.
    host_lost: BTreeSet<(usize, usize)>,
    zone_log: zones::ZoneLog,
    outage: Option<zones::Outage>,
    /// The round the stopped zone's hosts returned in.
    returned_at: Option<u64>,
    /// Whether each leftover entry's host held a pair in its volume record when the outage closed, in
    /// [`zones::ZoneLog::leftover`]'s order.
    paired_at_return: Vec<bool>,
    /// Each cell a stopped host held when it stopped, with that host, until the host returns.
    held_at_stop: Vec<(usize, usize)>,
    /// The restarts due to returned hosts, as cell and host, in ascending order.
    returns: Vec<(usize, usize)>,
    /// Whether the host loop runs a returning shard's restart, whose turns run the settle phase's checks.
    restarting_return: bool,
    /// Each tenure's first admitted operation, in a run on the `az` or the `large` layout.
    admissions: Vec<oracles::Admission>,
    degraded: degraded::DegradedLog,
    /// The reads and the writes of every tenure's serving duties, by key.
    duty_counts: DutyCounts,
    duty_hosts: DutyHosts,
    /// The volume-record writes of every tenure's serving duties that are drops of ended pairs, by key.
    duty_drops: DutyDrops,
    duty_moves: DutyMoves,
    /// The stale read the serving duties' store serves next, and whether it served one.
    stale_read: StaleRead,
    /// Each serving-duty write whose reply was unknown, by key, with whether it changed the value it conditioned on.
    duty_unknowns: DutyUnknowns,
    /// The faulted boot tenure of a store-result scenario, and its coverage pages' commits when its INVALIDATE was
    /// held and when the duties acknowledged it.
    faulted: Option<(Tenure, usize, Option<usize>)>,
    /// The withdrawal cause of the faulted boot tenure's authority, read when `Fleet::tear_down` took the tenure
    /// down; `None` while it serves or when its authority read `Serving` at its teardown.
    faulted_withdrawal: Option<crate::failover::serving::Cause>,
    /// [`DutyLog::torn`].
    torn: Vec<(u32, Tenure, bool)>,
    /// The cells whose next incarnation a tenure's exit queued, each with its member, its ended tenure and the round
    /// it ended, until that restart runs. The host loop runs each once every open loss has sent its drawn GETs, so a
    /// rerun's load and sweep take no round from them, and while its host is not paused (`Fleet::rerun_due`).
    reruns: std::collections::BTreeMap<usize, (usize, Tenure, u64)>,
    /// Each host's supervisors, one a cell ([`supervised::Supervisor`]).
    supervisors: supervised::Supervisors,
    /// The members whose next sealed report reaches its zone loop altered ([`faults::Action::ForgeReport`]).
    forging: Vec<usize>,
    /// The entries of `refused` whose restart was a returned host's (`Fleet::restart_returned`), by cell and member.
    /// The next incarnation runs as that restart again, so a tenure it serves, or a record that deposes it,
    /// completes the return in the zone log.
    returning: std::collections::BTreeSet<(usize, usize)>,
    /// The processes that hold (`Exit::Held`) from a returned host's restart ([`Fleet::restart_returned`]), by cell
    /// and member. When the hold's rerun is queued ([`Fleet::queue_held`]) the entry moves to `returning`, so
    /// `returning` holds an entry only while a next incarnation is queued. The restart a stall's end queues for the
    /// record's owner ([`Fleet::restart_named`]) takes the entry and runs as the return's restart. A new hold of the
    /// same process replaces the entry ([`Fleet::held`]).
    held_returns: std::collections::BTreeSet<(usize, usize)>,
    /// The entries of `refused` that a serving tenure's rerun (`Fleet::rerun`), a standby wait or a park's end
    /// queued, by cell and member, with the round that tenure, wait or park ended. The next incarnation's recovery
    /// counts its rounds from that round.
    rerun_starts: std::collections::BTreeMap<(usize, usize), u64>,
    /// The refusals that recurred, by cell and member: an entry of `refused` that the rerun of a refused incarnation
    /// queued ([`Fleet::rerun_refused`]), and a fresh activation's retry, which takes the mark as it starts, ahead
    /// of its result ([`Fleet::activate_fresh`]), so that a refusal of the retry stands marked. The host loop runs
    /// on for a refusal outside this set until its next incarnation's turn, and ends over one inside it.
    recurred: std::collections::BTreeSet<(usize, usize)>,
    /// The checkpoint drops the store committed, in commit order, which the report's evidence carries.
    drops: Vec<Dropped>,
    attempts: Vec<Attempt>,
    refuse_sweep: Option<u8>,
    opens_short: bool,
    asks: Option<stopped_tests::Asks>,
    muted: Option<(usize, std::ops::Range<u64>)>,
    unsessioned: Option<(usize, u64)>,
    foreign: Option<Target>,
    sweep_waits: Vec<(u8, u64)>,
    /// For this cell and object, the fleet ends the owner's entry ([`Fleet::end_owner_entry`]) and refuses the sweep
    /// GET.
    fence_sweep: Option<(usize, u8)>,
    /// A script selects the cell whose shard [`Fleet::fall_back`] passes to [`clear_behind_hold`].
    clock_clear: Option<usize>,
    clock_ahead_ns: u64,
    /// The processes whose restart, takeover, standby view period or park ended with an exit that names a rerun
    /// (`host::Exit::Rerun`, or a role read that failed), by cell and member, with the round it ended and whether it
    /// followed a loss. A standby wait's period that read its host named owner is such a view period. A held process
    /// (`Exit::Held`) whose next incarnation is a restart joins them once the device of the cell's volume completes
    /// commands again, with the round before that one ([`Fleet::rerun_held`]), or, under the fleet's rerun arm
    /// ([`Fleet::held_rerun_rounds`]), where its hold is recorded, with the round before the one its next
    /// incarnation is due in ([`Fleet::held_as_marked`]), and stays while its rerun finds no
    /// free tenure slot ([`Fleet::rerun_refused`]). The host loop runs the next incarnation from the round after
    /// that, as the process's supervisor starts it.
    ///
    /// A crash of the host, a new incarnation of the process and a replacement's first activation of the cell each
    /// drop the entry (`Fleet::drop_queued`).
    refused: std::collections::BTreeMap<(usize, usize), (u64, bool)>,
    /// The cells whose named standby waits again as a standby, by that standby's member: `Fleet::retake` records the
    /// wait after the next incarnation of a takeover that ended `Rerun::Takeover`, and after each rerun of a refused
    /// restart. While the record still names the member standby of an owner other than its host and the cell holds
    /// no tenure, or only the tenure an open loss took from it, the host loop runs on, so the agent's next witness
    /// reaches the wait; the agent sends one a window while the records name its target. An entry whose host is
    /// paused stays and holds no run open until the host resumes (`Fleet::retaking`).
    retakes: std::collections::BTreeMap<usize, usize>,
    former_ends: bool,
    retires_down: Option<u64>,
    /// The round `Fleet::retake` last recorded each cell's wait. `Fleet::unsent` reads it for the cells of
    /// [`Fleet::retakes`] alone.
    retaken: std::collections::BTreeMap<usize, u64>,
    /// The round the member's running agent last addressed each standby process a witness for each target, by the
    /// process's member and its shard; a boot of the member's host drops its entries. `Fleet::unsent` reads the
    /// record's present target against [`Fleet::retaken`] at the host loop's horizon.
    witnessed:
        std::collections::BTreeMap<(usize, u32), Vec<(crate::failover::retire::Target, u64)>>,
    /// Whether the host loop runs a due rerun of [`Fleet::refused`] ahead of a queued takeover in the same pass: the
    /// order of a held process's rerun and a standby's takeover that both became due in one round.
    rerun_first: bool,
    /// The fleet's rerun arm: the rounds behind the round a process ended `Exit::Held` after which its next
    /// incarnation is due, with no event of the script. `None` queues nothing for a hold, and a script's event
    /// reruns one ([`faults::Action::Rerun`]). The scenario (`Scenario::held_rerun`) or the case's row of the
    /// ended-attach table (`ended::rerun`) states the rounds of a history, and a case can set the field itself; most
    /// state none. With `Some(rounds)`, each place that records the hold of an incarnation the production composition
    /// ran ([`Fleet::held_as_marked`]) queues
    /// the process's next incarnation as [`Fleet::rerun_held`] does, with its entry due `rounds` rounds behind the
    /// round the incarnation ended, and leaves the device of the cell's volume as it is; the due round is the
    /// earliest the entry runs: the host loop gives it its turn at its first pass at or behind that round in which
    /// its host is not paused, which comes later where a recovery sweep or a takeover ahead of it in the pass
    /// takes rounds, and a turn that finds no free tenure slot runs no incarnation. Two paths mark a hold as a
    /// refusal that recurred ([`Fleet::recurred`]), and a marked hold keeps no host loop open, a due retry of an
    /// activation with no free tenure slot aside, which this doc states below. A returned host's restart that
    /// holds is a second exception: it takes the return's marker ([`Fleet::returning`]) again at each rerun,
    /// whether or not its entry is marked, and the settle phase of the drawn cycles starts only once no entry
    /// carries that marker, as [`Fleet::returns_done`] states.
    /// [`Fleet::rerun_refused`] marks a hold recorded inside the incarnation that a turn of the queue ran, also
    /// where it is the process's first hold behind a rerun exit. [`Fleet::activate_fresh`] marks an activation's
    /// retry as it starts, ahead of its result, so a hold of that retry which is queued as the activation's next
    /// retry stands marked, also where it is the process's first hold. Every other hold, a first activation's and
    /// a later hold of the same process outside a turn of the queue among them, is queued as a first refusal and
    /// keeps the host loop open to its rerun's turn as [`Fleet::refused_first`]
    /// and [`Fleet::fresh_first`] state. A held entry that its turn put back for want of a free tenure slot
    /// stays what it was: one marked as a refusal that recurred keeps the mark and keeps no host loop open, and
    /// a first refusal stays one. An activation's retry is no entry of that queue. From its due round on it is due,
    /// is counted and keeps the host loop open only while its owner's host runs, the record bears its marker out
    /// ([`Fleet::fresh_stands`]) and the store holds more flips than the activations that served cold or were refused
    /// for good ([`Fleet::fresh_dues`]). While its owner holds no free tenure slot it keeps the loop open whether or
    /// not its refusal is marked, and each pass of the loop that comes to the due activations and finds no owner of
    /// one with a free slot counts every due activation unslotted, once each ([`Fleet::run_hosts`]). A pass is no
    /// round: the loop can take several passes in one.
    ///
    /// Under the arm alone, five states of a held process are told apart. While its entry is queued the process
    /// runs no period of a wait, neither an idle one nor one that carries a witness ([`Fleet::awaits_rerun`]). A held
    /// activation whose shard leaves its host runs again as a restart, in the round its retry was due in
    /// ([`Fleet::queue_disowned`]), or in the script's round where an event of the script reruns the hold ahead of it. A
    /// restart's entry carries whether the held incarnation followed a loss and the round its recovery counts from
    /// ([`Fleet::queue_held`]). A second fault of the cell's volume ends the holder's hold, drops its queued entry, which
    /// is counted, and ends an activation's pending retry; a returned host's open return passes on to the entry of the
    /// fault's incarnation ([`Fleet::fail_volume`]). And the restart behind a stall's heal starts nothing over an
    /// activation that stands for a retry ([`Fleet::restart_named`]).
    ///
    /// A stated zero reads as one: an entry is due no earlier than the round behind the one its incarnation ended
    /// in. A count past the last round saturates there, and its entry never comes due. The queueing reads no state
    /// of the volume, so the arm reruns every process whose
    /// hold those places record, whatever held it. The rounds are the harness's own scale and state no seconds:
    /// one backoff of the production policy (`host::supervise`), 1 s to 8 s, is 10,000 to 80,000 rounds against
    /// a horizon of [`hosts::HORIZON_ROUNDS`].
    held_rerun_rounds: Option<u64>,
    cycles: cycles::CycleLog,
    /// Each zone double's create, attach and detach requests the zone loop sent, in double order.
    zone_requests: Vec<[u32; 3]>,
    /// Whether the planted detach of [`Plant::DownDetach`] was sent.
    down_detached: bool,
    /// The cells whose every tenure's capture pass is due at its open ([`open_policy`]): each such tenure publishes
    /// a checkpoint of its own at its open, a tenure that loaded a named checkpoint included, and its World records
    /// that capture as a cut of its own ([`World::note_capture`]). Empty unless a case sets it.
    capturing: Vec<usize>,
    /// The hosts the directory lists `Draining` from each loop's first tick ([`Fleet::directory`]), unless the run
    /// retires one. Empty unless a case names them, and a case names them before any loop ticks: the listing's
    /// version counts a retirement alone, and a loop refuses a listing that changed at an unchanged version
    /// (`Directory::succeeds`).
    draining: Vec<u64>,
    /// `Some((start, Some(end)))` holds for rounds `start..end`; `Some((start, None))` holds for rounds `start..`.
    zone_hold: Option<(u64, Option<u64>)>,
    sealing: Option<u16>,
    /// The cells whose tenures' serving duties are built with no capture policy and no roll cap, a build no deployed
    /// host has: such a tenure publishes no checkpoint and starts no roll at its bound.
    plain: Vec<usize>,
    /// The objects the boot workload of each cell of [`Fleet::capturing`] invalidates after its own INVALIDATE
    /// ([`Fleet::invalidate_each`]), so that a capture pass of the boot tenure walks a resident set that lacks them.
    /// Empty unless a case sets it.
    also_invalidated: Vec<u8>,
    /// The rounds since the hosts started after which an unsettled host scenario stops as stalled:
    /// `hosts::HORIZON_ROUNDS`, or fewer in a control that expects the stall.
    horizon: u64,
    /// In the lapsed-witness case, the rounds between the standby's read of the run's first witness out of its inbox
    /// and its period's clock read, and whether that period reads the witness at its send time instead (the planted
    /// defect). `host::stand_by`'s period drains the inbox (`Inbox::nomination`) and resolves its peers before it
    /// reads the clock for `Takeover::nominated`, so a period that stalls there holds a witness the inbox has given
    /// up, and a witness the agent sends meanwhile is a new inbox entry. The held witness's period runs ahead of the
    /// inbox's other work once its rounds have passed.
    witness_hold: Option<(u64, bool)>,
    /// The kept-owner case's knob: every teardown after a `Rerun` or `Held` exit reads as one whose owner kept its
    /// custody, as a teardown that ran past its patience does.
    kept_owner: bool,
    /// `metadata_fails` identifies the target cell and tenure for a one-shot `-EIO` on a checkpoint-slot or
    /// delta-block write.
    metadata_fails: Option<(usize, Tenure)>,
    /// For each cell whose tenure named an exit with a GET in flight at the cell: that tenure, and the round at which
    /// [`Fleet::tear_down_ended`] first held its teardown for the GET.
    exit_waits: std::collections::BTreeMap<usize, (Tenure, u64)>,
    /// The retired-park control's knob: a retired serving tenure's parked process publishes no status.
    park_unpublished: bool,
    /// When true, [`Fleet::control_wave`] sends the apart case's restart on the first tick at which
    /// [`Fleet::rising_at`] lists zero bring-ups for [`waves::APART`]. A GET of the cell's recovery sweep can be in
    /// flight on that tick.
    restart_in_sweep: bool,
    /// The held witness: the entry the standby's period read out of its inbox, and the round of that read. The
    /// inbox holds no entry for its member and volume from then on, so `Fleet::deliver` queues a later witness
    /// behind it and replaces nothing. The witness stays held until its period ends (`Fleet::run_hosts`). The host
    /// loop stays open while a witness is held, the stalled process runs no other period, and a crash of its host
    /// drops the witness unread and ends the hold. While its host is paused the held period does not end and the
    /// host loop does not wait for it; it ends once the host runs.
    held_witness: Option<(
        (
            usize,
            crate::failover::records::VolumeId,
            crate::failover::detect::host::Revalidated,
            u64,
        ),
        u64,
    )>,
    /// If the period holding `held_witness` reads its clock before stalling, `held_read` stores that reading.
    held_read: Option<u64>,
    /// The runnable-actor decisions [`Fleet::runnable`] recorded. A decision the replay refused is not among them.
    actor_turns: u64,
    /// Whether [`Fleet::runnable`] records the round's runnable actors: true in every run but the replay control's
    /// sibling, which shows the decision is what refuses another set of actors.
    record_actors: bool,
    /// The parked processes, each until a view period of its park (`host::serve::wait`) ends it. One parked after a
    /// restart that ended with a parking exit (`host::Exit::parks`) holds the tenure slot its incarnation took and
    /// publishes no status. One parked after a serving tenure's `Retire` exit (`Fleet::park_retired`) publishes the
    /// tenure's last status as `Parked`; the slot of its torn-down tenure stays taken, and the park frees no slot when
    /// it ends.
    parks: Vec<handoff::Parked>,
    /// The tenure slots of parks that ended since the host loop last freed them ([`Fleet::free_unparked`]), which it
    /// does before it next reads or takes a slot.
    unparked: Vec<usize>,
    /// The restart grace the ended-target handoff set on every agent, which an agent built later takes too.
    grace_us: Option<u64>,
    /// With `hands_last_read` set, a host hands its agent the last records it read even when `unread` is true and
    /// `reread_period()` is set.
    hands_last_read: bool,
    /// Each running host rereads its zone's shard records at this interval, measured in host rounds.
    reread: Option<u64>,
    /// The deploy wave's links, controller and log, in a scenario whose duties take planned requests.
    waves: waves::Waves,
    alarms: alarms::AlarmLog,
    sealers: alarms::Sealers,
    disks: Vec<lost::Disk>,
}

/// Each tenure's grounds and pools, by the member whose load takes them.
struct Slots<'w> {
    grounds: &'w [Grounds],
    pools: &'w [Pools<'w>],
    members: Vec<usize>,
    used: Vec<bool>,
}

impl<'w> Slots<'w> {
    fn take(&mut self, member: usize) -> (&'w Grounds, &'w Pools<'w>) {
        let at = (0..self.members.len())
            .find(|&at| !self.used[at] && self.members[at] == member)
            .unwrap_or_else(|| panic!("a free tenure slot of the host {member}"));
        self.used[at] = true;
        (&self.grounds[at], &self.pools[at])
    }

    /// Whether `member` holds a tenure slot no tenure took.
    fn free(&self, member: usize) -> bool {
        (0..self.members.len()).any(|at| !self.used[at] && self.members[at] == member)
    }

    /// The index of the taken slot of `grounds`, which a parked process keeps.
    fn index_of(&self, grounds: &'w Grounds) -> usize {
        (0..self.members.len())
            .find(|&at| self.used[at] && std::ptr::eq(&self.grounds[at], grounds))
            .expect("a taken tenure slot")
    }

    /// Frees the slot at `at`, which a park held.
    fn release_at(&mut self, at: usize) {
        assert!(self.used[at], "a parked process's slot is taken");
        self.used[at] = false;
    }

    /// Frees the slot of `grounds`, which `member` took for an incarnation that acquired no tenure.
    fn put_back(&mut self, member: usize, grounds: &'w Grounds) {
        let at = (0..self.members.len())
            .find(|&at| self.used[at] && std::ptr::eq(&self.grounds[at], grounds))
            .expect("a taken tenure slot");
        assert_eq!(self.members[at], member, "the slot's own host");
        self.used[at] = false;
    }
}

/// `device_reads` returns what the tenure's device double read since its attach, by its `capture`: the bytes of the
/// load's reads, the bytes of the read-backs of a capture pass, and the units of both, the load's by
/// [`slot_units_read`]. A read-back is a read of a range that one earlier write of the same attach covers whole.
fn device_reads(mut capture: Capture) -> (u64, u64, SlotReads) {
    use crate::storage::device::sim::Captured;
    use crate::storage::{IO_UNIT, Operation};
    let (mut written, mut back_units) = (Vec::new(), Vec::new());
    let (mut load, mut back) = (0_u64, 0_u64);
    capture.events.retain(|event| {
        let Captured::Submitted {
            operation, device, ..
        } = event
        else {
            return true;
        };
        let bytes = u64::from(device.byte_len());
        let within = |write: &crate::storage::DeviceRange| {
            write.start() <= device.start() && device.end() <= write.end()
        };
        match operation {
            Operation::Write => written.push(*device),
            Operation::Read if written.iter().any(within) => {
                back = back.saturating_add(bytes);
                let end = device.end().div_ceil(IO_UNIT as u64) as u32;
                back_units.extend((device.start() / IO_UNIT as u64) as u32..end);
                return false;
            }
            Operation::Read => load = load.saturating_add(bytes),
        }
        true
    });
    let units = (!capture.overflow).then(|| (slot_units_read(&capture), back_units));
    (load, back, units)
}

type Live<'w> = Vec<Option<Serving<'w>>>;

impl<'c> Fleet<'c> {
    /// Draws the topology and seeds every cell's records and media.
    ///
    /// # Panics
    ///
    /// On a shape `Shape::check` refuses.
    fn seeded(config: &'c Config, draws: &mut Draws, wait: u32) -> Result<Self, Refusal> {
        let shape = &config.shape;
        let checked = shape.check();
        assert_eq!(checked, Ok(()), "a fleet is seeded from a checked shape");
        let topology = Topology::draw(shape, draws)?;
        let store = Shared::new();
        let capacity = NonZeroU32::new(shape.shards).expect("a checked shard count");
        let routes = ShardRoutes::new(capacity, &mut EngineBudget::new(1 << 20));
        let routes = Arc::new(routes.expect("the shard routes"));
        // `DamagedRoot` counts as planted where it rewrites a seed that holds an earlier format.
        let mut damaged = false;
        let cells: Vec<Cell> = (topology.placements.iter().enumerate())
            .map(|(at, placement)| {
                let mut seed = config.scenario.seed(at);
                if config.planted_at(Plant::DamagedRoot, at)
                    && let Some((warm, _)) = seed.earlier
                {
                    seed.earlier = Some((warm, true));
                    damaged = true;
                }
                let seed = (shape.objects, seed);
                Cell::new(&store, &routes, &topology, *placement, seed)
            })
            .collect();
        let members = topology.members.len();
        let faults = Faults::new(config.script().0, members);
        let plain = match config.scenario {
            Scenario::ColdFallback(hosts::Fallback::Intact | hosts::Fallback::Damaged) => {
                vec![hosts::FAULTED]
            }
            _ => Vec::new(),
        };
        let mut fleet = Self {
            config,
            store,
            topology,
            cells,
            round: 0,
            wait,
            flights: Vec::new(),
            swept: 0,
            swept_missing: 0,
            swept_failed: 0,
            swept_whole: 0,
            neighbours: Vec::new(),
            window: false,
            recovering: None,
            watched: Vec::new(),
            volume_faults: Vec::new(),
            activations: Vec::new(),
            crashes: 0,
            reconciled: Reconciled::default(),
            planted: damaged,
            volume_reads: std::cell::RefCell::new(Vec::new()),
            uncommitted: std::cell::Cell::new(false),
            seeded_volumes: 0,
            fence_commits: 0,
            hosts: Vec::new(),
            faults,
            log: HostLog::default(),
            takeover_blockers: Vec::new(),
            nominated: VecDeque::new(),
            retries: std::collections::BTreeSet::new(),
            roleless: std::collections::BTreeSet::new(),
            readings: std::collections::BTreeMap::new(),
            probe_keys: std::collections::BTreeMap::new(),
            beat_keys: std::collections::BTreeMap::new(),
            directories: std::collections::BTreeMap::new(),
            losses: Vec::new(),
            host_start: 0,
            reader: crate::failover::report::Reader::default(),
            deposed: Vec::new(),
            deposed_children: std::collections::BTreeMap::new(),
            resumed: Vec::new(),
            reconcilers: Vec::new(),
            step_commits: 0,
            peak_roles: Vec::new(),
            recon: ReconLog::default(),
            zones: Vec::new(),
            listings: plane::Listings::default(),
            draws: None,
            draw_refusal: None,
            tallied: Default::default(),
            viewed: Default::default(),
            rises: Vec::new(),
            restart_logged: None,
            restart_rises: Vec::new(),
            owner_replies: Default::default(),
            owner_writes: Default::default(),
            released: BTreeSet::new(),
            loss_seq: 0,
            watching: None,
            raced: Default::default(),
            moved: Default::default(),
            crossing: Default::default(),
            race_queue: None,
            race_logged: None,
            volumes: Default::default(),
            restarts: VecDeque::new(),
            host_lost: BTreeSet::new(),
            zone_log: Default::default(),
            outage: None,
            returned_at: None,
            paired_at_return: Vec::new(),
            held_at_stop: Vec::new(),
            returns: Vec::new(),
            restarting_return: false,
            admissions: Vec::new(),
            degraded: Default::default(),
            duty_counts: DutyCounts::default(),
            duty_hosts: DutyHosts::default(),
            duty_drops: DutyDrops::default(),
            duty_moves: DutyMoves::default(),
            stale_read: StaleRead::default(),
            duty_unknowns: DutyUnknowns::default(),
            faulted: None,
            faulted_withdrawal: None,
            torn: Vec::new(),
            reruns: std::collections::BTreeMap::new(),
            supervisors: supervised::Supervisors::default(),
            forging: Vec::new(),
            returning: std::collections::BTreeSet::new(),
            held_returns: std::collections::BTreeSet::new(),
            rerun_starts: std::collections::BTreeMap::new(),
            recurred: std::collections::BTreeSet::new(),
            drops: Vec::new(),
            attempts: Vec::new(),
            refuse_sweep: None,
            opens_short: false,
            asks: None,
            muted: None,
            unsessioned: None,
            foreign: None,
            sweep_waits: Vec::new(),
            fence_sweep: None,
            clock_clear: None,
            clock_ahead_ns: 0,
            refused: std::collections::BTreeMap::new(),
            retakes: std::collections::BTreeMap::new(),
            former_ends: false,
            retires_down: None,
            retaken: std::collections::BTreeMap::new(),
            witnessed: std::collections::BTreeMap::new(),
            rerun_first: false,
            held_rerun_rounds: config.scenario.held_rerun().or_else(ended::rerun),
            capturing: Vec::new(),
            draining: Vec::new(),
            zone_hold: None,
            sealing: None,
            plain,
            also_invalidated: Vec::new(),
            horizon: hosts::HORIZON_ROUNDS,
            witness_hold: None,
            kept_owner: false,
            metadata_fails: None,
            exit_waits: std::collections::BTreeMap::new(),
            park_unpublished: false,
            restart_in_sweep: false,
            held_witness: None,
            held_read: None,
            actor_turns: 0,
            record_actors: true,
            parks: Vec::new(),
            unparked: Vec::new(),
            waves: waves::Waves::start(),
            grace_us: None,
            hands_last_read: false,
            reread: None,
            cycles: cycles::CycleLog::default(),
            zone_requests: Vec::new(),
            down_detached: false,
            alarms: Default::default(),
            sealers: Default::default(),
            disks: config.scenario.disks(),
        };
        if config.scenario == Scenario::Cycles {
            let roster = roster::Roster::of(config);
            let (episodes, kinds) = cycles::draw((&fleet.topology, &roster), draws, config.drawn)?;
            fleet.cycles.script = (episodes.iter())
                .map(|episode| (episode.action.clone(), Reach::of(episode), episode.heal))
                .collect();
            fleet.faults = Faults::new(episodes, members);
            let admitted = fleet.faults.admit(config.profile).is_ok()
                && fleet.faults.admit_planes(config.shape.zones).is_ok();
            assert!(
                admitted,
                "the drawn rounds hold legal kinds and one outage a plane"
            );
            fleet.cycles.kinds = kinds;
        }
        fleet.plant_unhealed();
        fleet.seeded_volumes = fleet.commits(|key| matches!(key, Key::Volume(_)));
        Ok(fleet)
    }

    fn play(config: &'c Config, mut draws: Draws, wait: u32) -> Result<Report, Stopped> {
        if config.scenario.hosted() {
            return Self::play_hosts(config, draws, wait);
        }
        let mut fleet = Self::seeded(config, &mut draws, wait)?;
        let mut schedule = fleet.order(&mut draws, false)?;
        if !config.planted(Plant::NoCrashEpisode) {
            schedule.extend(fleet.order(&mut draws, true)?);
        } else {
            fleet.planted = true;
        }
        let grounds: Vec<Grounds> = (schedule.iter())
            .map(|&(at, _)| Grounds::shared(fleet.share(at)))
            .collect();
        let pools: Vec<Pools<'_>> = grounds.iter().map(Pools::new).collect();
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        for (slot, &(at, after_crash)) in schedule.iter().enumerate() {
            let ground = (&grounds[slot], &pools[slot]);
            fleet.recover(&mut live, ground, (at, after_crash), &mut draws)?;
            fleet.reconcile();
        }
        fleet.plant_records();
        // A restart run tears no tenure down, so a tenure whose duties named an exit is still in its slot: the close
        // leaves it uncounted.
        for (cell, serving) in fleet.cells.iter_mut().zip(&live) {
            if let Some(serving) = serving {
                cell.close(serving, true);
            }
        }
        let decisions = draws.decisions();
        let tape = draws.finish()?;
        Ok(fleet.report(&live, decisions, tape))
    }

    fn play_hosts(config: &'c Config, mut draws: Draws, wait: u32) -> Result<Report, Stopped> {
        Self::seeded(config, &mut draws, wait)?.play_script(draws)
    }

    /// Boots every owner as `play` does, has each acknowledge one FILL and one INVALIDATE, starts the hosts and
    /// runs the fault script the fleet holds, which `seeded` takes from the scenario.
    fn play_script(self, draws: Draws) -> Result<Report, Stopped> {
        self.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots))
    }

    /// [`Fleet::play_script`] with `run` in place of the host loop: `run` takes the booted fleet, its live tenures
    /// and its tenure slots once the hosts started, and the report follows what it left.
    ///
    /// # Panics
    ///
    /// On a thread whose inline-recovery flag is unset, before a draw: the recovery pools and store lanes such a
    /// thread starts run their jobs on threads of their own. `play_within` binds [`Inline`] for the runs it plays,
    /// and a caller that plays a seeded fleet binds it first.
    fn play_script_with(
        self,
        mut draws: Draws,
        run: impl for<'w> FnOnce(&mut Self, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
    ) -> Result<Report, Stopped> {
        assert!(
            crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get),
            "a fleet's script plays under inline recovery"
        );
        let mut fleet = self;
        let boot = fleet.order(&mut draws, false)?;
        let mut members: Vec<usize> = (fleet.cells.iter())
            .flat_map(|cell| [cell.placement.owner, cell.placement.standby])
            .collect();
        if fleet.config.scenario == Scenario::Cycles {
            let hosts = fleet.topology.members.len();
            members = (0..hosts)
                .flat_map(|member| [member; cycles::SLOTS_PER_HOST])
                .collect();
        } else if fleet.config.zoned() {
            // Two more slots per owned shard bring `az` to 32 tenure slots.
            let owners = fleet.cells.iter().map(|cell| cell.placement.owner);
            members.extend(owners.flat_map(|owner| [owner; 2]));
            let hosts = fleet.topology.members.len();
            members.extend(0..hosts);
            if fleet.config.scenario == Scenario::ZonePaused {
                // The paused host's standbys take its shards over, and every host restarts the shards it holds on its
                // zone's return: two more slots per host.
                let hosts = fleet.topology.members.len();
                members.extend((0..hosts).flat_map(|member| [member; 2]));
            }
        } else if fleet.config.scenario.repairs() {
            let hosts = fleet.topology.members.len();
            members.extend((0..hosts).flat_map(|member| [member; REPAIR_SLOTS]));
        }
        if fleet.config.scenario.duty_faulted() {
            members.push(fleet.cells[hosts::DUTY_CELL].placement.owner);
        }
        for _ in 0..fleet.config.scenario.fallback_slots() {
            members.push(fleet.cells[hosts::FAULTED].placement.owner);
        }
        if fleet.config.scenario.returns() {
            members.extend(fleet.cells.iter().map(|cell| cell.placement.owner));
        }
        assert_eq!(
            members.len(),
            fleet.config.slots() as usize,
            "the checked slots: on a two-zone layout each member holds one slot past its seeded roles and owned shards, for a takeover of a shard whose standby its zone's reconciler enrolled it as, beside the takeover of the shard its seeded standby role names"
        );
        let returns = fleet.return_slots();
        let planned = u32::try_from(members.len() + returns.len()).unwrap_or(u32::MAX);
        bounds::tenures(planned).map_err(Stopped::Shape)?;
        members.extend(returns);
        let grounds: Vec<Grounds> = (members.iter())
            .map(|&member| Grounds::shared(fleet.share_on(member)))
            .collect();
        let pools: Vec<Pools<'_>> = grounds.iter().map(Pools::new).collect();
        let mut slots = Slots {
            grounds: &grounds,
            pools: &pools,
            used: vec![false; members.len()],
            members,
        };
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        for &(at, _) in &boot {
            (fleet.log.boot).push(fleet.cells[at].placement.shard.get());
            let ground = slots.take(fleet.cells[at].placement.owner);
            fleet.recover(&mut live, ground, (at, false), &mut draws)?;
        }
        fleet.workload(&mut live);
        fleet.start_hosts();
        fleet.draws = Some(draws);
        let ran = run(&mut fleet, &mut live, &mut slots);
        let draws = fleet.draws.take().expect("the run's decisions");
        ran?;
        fleet.settle_attempts();
        fleet.log.fired = fleet
            .faults
            .fired
            .iter()
            .map(|fired| fired.map(|(at, _)| at))
            .collect();
        fleet.plant_records();
        fleet.plant_admission();
        fleet.settle_attempts();
        // A tenure whose exit still awaits its teardown, on a host that stayed paused, is one whose duties named an
        // exit: the close leaves it uncounted. A tenure whose bring-up is in progress has not served, so its close
        // counts no withdrawal.
        let rising: Vec<usize> = fleet.rises.iter().map(|rise| rise.at).collect();
        for (at, (cell, serving)) in fleet.cells.iter_mut().zip(&live).enumerate() {
            if let Some(serving) = serving {
                cell.close(serving, !rising.contains(&at));
            }
        }
        let slots = live.iter().skip(fleet.cells.len());
        for (&(at, _), serving) in fleet.deposed.iter().zip(slots) {
            if let Some(serving) = serving {
                fleet.cells[at].close(serving, false);
                // A tenure that withdrew on a host that stayed paused awaits its teardown and serves nothing.
                fleet.log.unwithdrawn += u32::from(!serving.withdrawn);
            }
        }
        let decisions = draws.decisions();
        let tape = draws.finish()?;
        Ok(fleet.report(&live, decisions, tape))
    }

    /// The tenure slots a run's returning hosts restart over, outside `Config::slots`: for each crash whose script
    /// heals it in a one-zone host run, one slot per role of each crashed host, the owner and standby roles its
    /// placement gives it. A returning host restarts each shard whose record still names it owner, such as one whose
    /// takeover's reply was unknown and did not commit, and a slot a crashed tenure held keeps that tenure's storage
    /// state, so each restart takes a slot of its own. A two-zone run's slots already hold two per owned shard.
    fn return_slots(&self) -> Vec<usize> {
        if !self.config.scenario.hosted() || self.config.zoned() {
            return Vec::new();
        }
        let healed = (self.faults.episodes.iter())
            .filter(|episode| episode.action == faults::Action::Crash && episode.heal.is_some());
        let crashed = healed.flat_map(|episode| episode.scope.iter().copied());
        crashed
            .filter(|&member| member < self.topology.members.len())
            .flat_map(|member| {
                let roles = (self.cells.iter())
                    .filter(|cell| {
                        cell.placement.owner == member || cell.placement.standby == member
                    })
                    .count();
                std::iter::repeat_n(member, roles)
            })
            .collect()
    }

    /// Each serving tenure, in shard order, opens its suffix, publishes a FILL of a new object and acknowledges an
    /// INVALIDATE of its first checkpoint object. The tenure of a cell in [`Fleet::capturing`] then acknowledges an
    /// INVALIDATE of each object of [`Fleet::also_invalidated`].
    fn workload(&mut self, live: &mut Live<'_>) {
        let fill = self.config.shape.objects + 1;
        for at in 0..self.cells.len() {
            if live[at].is_some() {
                self.cells[at].acknowledged = self.acknowledge(live, at, (fill, BOOT_INVALIDATE));
                if self.capturing.contains(&at) {
                    self.invalidate_each(live, at);
                }
            }
        }
    }

    /// Cell `at`'s serving tenure holds an INVALIDATE of each object of [`Fleet::also_invalidated`] in one owner
    /// turn, so no capture pass walks between two of the holds, and its duties' turns then acknowledge them
    /// ([`duties_acknowledged_each`]). An object whose hold removes no entry is left out. A held INVALIDATE no
    /// turn acknowledged stays unsettled, as [`Fleet::acknowledge`] leaves its own. With no object named, the
    /// tenure takes no turn.
    fn invalidate_each(&mut self, live: &mut Live<'_>, at: usize) {
        let Some(serving) = live[at].as_mut() else {
            return;
        };
        let tenure = serving.tenure;
        let removed = |n: &u8| super::hold(serving, *n) == Ok(true);
        let held: Vec<u8> = (self.also_invalidated.iter().copied())
            .filter(removed)
            .collect();
        let cell = &mut self.cells[at];
        let mut turn = cell_turn(&mut self.flights, at);
        let acknowledged = duties_acknowledged_each(&mut cell.world, serving, &held, &mut turn);
        drop(turn);
        for n in held {
            if acknowledged.contains(&n) {
                cell.invalidated.insert(n);
            } else {
                let page = cell.page_key(n);
                cell.unsettled.push((n, page, tenure));
            }
        }
    }

    /// Cell `at`'s serving tenure opens its suffix, publishes a FILL of object `fill` and acknowledges an INVALIDATE
    /// of object `invalidate`. Returns whether it acknowledged both. Before it returns, the cell's World observes a
    /// checkpoint the tenure's duties published ([`note_capture`]): the open, the FILL and a faulted tenure's ended
    /// duties turn the duties with no observation of their own, and a hold that removes no entry runs no
    /// acknowledgement turn.
    fn acknowledge(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        (fill, invalidate): (u8, u8),
    ) -> bool {
        let Some(serving) = live[at].as_mut() else {
            return false;
        };
        let tenure = serving.tenure;
        let mut turn = cell_turn(&mut self.flights, at);
        let world = &mut self.cells[at].world;
        let opened = duties_opened(serving, &mut |serving| turn(world, serving));
        drop(turn);
        let submitted = self.page_counts(at);
        let mut turn = cell_turn(&mut self.flights, at);
        let world = &mut self.cells[at].world;
        let filled = opened && filled(world, serving, fill, &mut turn);
        drop(turn);
        if filled {
            self.admit(at, tenure, oracles::Admitted::Fill, submitted);
        }
        let submitted = self.page_counts(at);
        let held = opened && super::hold(serving, invalidate) == Ok(true);
        let faulted = at == hosts::DUTY_CELL && self.faulted.is_some_and(|(of, ..)| of == tenure);
        let held_at = faulted.then(|| self.page_commits(at));
        let mut turn = cell_turn(&mut self.flights, at);
        let world = &mut self.cells[at].world;
        let acknowledged = held && duties_acknowledged(world, serving, invalidate, &mut turn);
        drop(turn);
        if let Some(held_at) = held_at {
            let acknowledged_at = acknowledged.then(|| self.page_commits(at));
            self.faulted = Some((tenure, held_at, acknowledged_at));
            let stale = match self.config.scenario {
                Scenario::RecordRegressed => Some(Stale::Record),
                Scenario::RecordNamespace => Some(Stale::Namespace),
                _ => None,
            };
            let unserved = self.config.planted_at(Plant::NamespaceUnserved, at);
            self.planted |= unserved && stale == Some(Stale::Namespace) && acknowledged;
            let stale = stale.filter(|&stale| !(unserved && stale == Stale::Namespace));
            if let Some(stale) = stale.filter(|_| acknowledged) {
                // The next record view of the acknowledged tenure reads the shard record's version before its last,
                // or its current version under another namespace.
                let shard = self.cells[at].placement.shard;
                self.stale_read.aim(shard, stale);
                let mut turn = cell_turn(&mut self.flights, at);
                let world = &mut self.cells[at].world;
                duties_ended(serving, &mut |serving| turn(world, serving));
            }
        }
        if acknowledged {
            self.cells[at].invalidated.insert(invalidate);
            self.admit(at, tenure, oracles::Admitted::Invalidate, submitted);
        } else if held {
            let page = self.cells[at].page_key(invalidate);
            self.cells[at].unsettled.push((invalidate, page, tenure));
        }
        note_capture(&mut self.cells[at].world, serving);
        filled && acknowledged
    }

    /// The stored keys `of` selects.
    fn keys(&self, of: impl Fn(&Key) -> bool) -> usize {
        self.store.0.borrow().keys().filter(|key| of(key)).count()
    }

    /// The commits of every stored key `of` selects, keys created after seeding included.
    fn commits(&self, of: impl Fn(&Key) -> bool) -> usize {
        let store = self.store.0.borrow();
        let keys = store.keys().filter(|key| of(key));
        keys.map(|key| store.commit_count(key)).sum()
    }

    /// A volume-record commit counts when both versions decode and its only change is to remove one or more ended
    /// pairs.
    fn drop_commits(&self) -> usize {
        let store = self.store.0.borrow();
        let keys = store.keys().filter(|key| matches!(key, Key::Volume(_)));
        let dropped = |key: &Key| {
            let versions = store.versions(key).windows(2);
            versions
                .filter(|pair| drops_ended_pairs(&pair[0].value, &pair[1].value))
                .count()
        };
        keys.map(dropped).sum()
    }

    /// When reconcilers run, their attach records and the hosts' enrollments rewrite volume records, so only the
    /// volume records created after seeding count as volume writes. The counts leave out each shard whose volume the
    /// injector marked lost: its generation-changing commits, the volume records its create steps returned, its
    /// receipts and its flip requests.
    fn volumes(&self) -> Volumes {
        let seeded = self.cells.len();
        let lost = &self.volumes.lost;
        let kept = |shard: &crate::net::ownership::Shard| !lost.contains(&shard.get());
        let lost_shards: BTreeSet<u32> = lost.iter().copied().collect();
        let made: usize = lost_shards.iter().map(|&shard| self.made_for(shard)).sum();
        // The store's flip log counts commits, so a lost shard is excused one flip for each commit of its record
        // that changed the generation.
        let flipped: usize = (lost_shards.iter())
            .map(|&shard| {
                let history = self.cells[shard as usize - 1].history(&self.store);
                let changed = history.windows(2);
                changed
                    .filter(|pair| pair[0].generation != pair[1].generation)
                    .count()
            })
            .sum();
        let volume_writes = match self.repairs() {
            true => (self.keys(|key| matches!(key, Key::Volume(_))) - seeded).saturating_sub(made),
            false => (self.commits(|key| matches!(key, Key::Volume(_))) - self.seeded_volumes)
                .saturating_sub(self.fence_commits + self.drop_commits()),
        };
        Volumes {
            flips: (self.store.0.borrow().flips.len()).saturating_sub(flipped),
            volume_writes,
            receipts: self.commits(|key| matches!(key, Key::Replacement(shard) if kept(shard))),
            flip_requests: (self.cells.iter())
                .filter(|cell| kept(&cell.placement.shard))
                .map(|cell| cell.flip_requests)
                .sum(),
            void_requests: (self.cells.iter())
                .filter(|cell| kept(&cell.placement.shard))
                .map(|cell| cell.void_requests)
                .sum(),
        }
    }

    /// For each shard whose volume the injector marked lost: its generation's rise over the run and the volumes a
    /// create step returned for it.
    fn replaced(&self) -> Vec<(u64, usize)> {
        let lost = self.volumes.lost.iter();
        lost.map(|&shard| {
            let history = self.cells[shard as usize - 1].history(&self.store);
            let generation =
                |record: Option<&ShardRecord>| record.map_or(0, |r| r.generation.get());
            let rise = generation(history.last()) - generation(history.first());
            (rise, self.made_for(shard))
        })
        .collect()
    }

    fn losses(&self) -> oracles::Losses {
        let held = |&(at, member): &(usize, usize)| {
            let shard = self.cells[at].placement.shard.get();
            (shard, self.topology.members[member].host)
        };
        oracles::Losses {
            volumes: self.volumes.lost.clone(),
            hosts: self.host_lost.iter().map(held).collect(),
        }
    }

    fn shard_of(&self, at: usize) -> u64 {
        u64::from(self.cells[at].placement.shard.get())
    }

    fn order(&self, draws: &mut Draws, after_crash: bool) -> Result<Vec<(usize, bool)>, Refusal> {
        let mut remaining: Vec<usize> = (0..self.cells.len()).collect();
        let mut order = Vec::new();
        while !remaining.is_empty() {
            let shards: Vec<u64> = remaining.iter().map(|&at| self.shard_of(at)).collect();
            let at = remaining.remove(draws.pick(draws::NEXT, Tag::Shard, &shards)?);
            order.push((at, after_crash));
        }
        Ok(order)
    }

    /// The share of cell `at`'s holder. `Fleet::play` plants the whole share by cell and a host scenario by host.
    fn share(&self, at: usize) -> HostShare {
        let member = self.cells[at].holder;
        let index = if self.config.scenario.hosted() {
            member
        } else {
            at
        };
        self.share_of(member, index)
    }

    fn share_on(&self, member: usize) -> HostShare {
        self.share_of(member, member)
    }

    /// The host share divided over `member`'s roles, or whole when the profile plants `WholeShare` at `index`.
    fn share_of(&self, member: usize, index: usize) -> HostShare {
        let whole = self.config.planted_at(Plant::WholeShare, index);
        HostShare {
            bytes: self.config.shape.share_bytes,
            interval: SHARE_INTERVAL_US,
            owners: match whole {
                true => 1,
                false => self.divisor(member),
            },
        }
    }

    /// The divisor of `member`'s recovery share: the shape's static `roles_max` in a reconciler scenario, whose roles
    /// move, and the host's seeded roles otherwise.
    fn divisor(&self, member: usize) -> u32 {
        match self.config.scenario.repairs() {
            true => self.config.shape.roles_max,
            false => self.topology.roles(member),
        }
    }

    /// Records the round's runnable actors as a forced decision at `draws::ACTORS` ([`Fleet::draws`]): each running
    /// host by member, each live tenure that steps by `TENURES` (1,000) plus its slot, and each running reconciler by
    /// `RECONCILERS` (2,000) plus its index; a round with none of them records the one value `IDLE` (3,000). Returns
    /// whether the round runs: a replay whose tape names another set refuses the decision, which
    /// [`Fleet::draw_refusal`] keeps, and no actor of the round steps. [`Fleet::turn`] calls it once the hosts
    /// started; a boot round records no decision.
    fn runnable(&mut self, live: &Live<'_>) -> bool {
        /// The value of tenure slot 0, above every host's member.
        const TENURES: u64 = 1_000;
        /// The value of reconciler 0, above every tenure slot's value.
        const RECONCILERS: u64 = 2_000;
        /// The candidate of a round with no runnable actor, above every host, tenure and reconciler value.
        const IDLE: u64 = 3_000;
        // One value names one actor in every fleet inside `bounds::LIMITS`, so two rounds with different actors
        // never record the same values. A fleet has one host per member of its zones. The live table has one slot
        // per shard and one more per deposed tenure, and each tenure of a host run took one of the run's tenure
        // slots for itself, whose count `bounds::tenures` keeps within `LIMITS.tenures`. Each zone has its shape's
        // reconcilers, and `Plant::WideCap` adds one, so the reconcilers' bound is strict.
        const _: () = assert!(bounds::LIMITS.zones as u64 * bounds::LIMITS.hosts as u64 <= TENURES);
        const _: () = assert!(
            (bounds::LIMITS.shards + bounds::LIMITS.tenures) as u64 <= RECONCILERS - TENURES
        );
        const _: () = assert!(
            (bounds::LIMITS.zones as u64 * bounds::LIMITS.reconcilers as u64) < IDLE - RECONCILERS
        );
        if self.draw_refusal.is_some() {
            return false;
        }
        if !self.record_actors {
            return true;
        }
        let Some(mut draws) = self.draws.take() else {
            return true;
        };
        let hosts =
            (0..self.hosts.len()).filter(|&member| self.hosts[member].up == hosts::Up::Running);
        let tenures = (0..live.len())
            .filter(|&slot| live[slot].is_some() && self.stepping(slot))
            .map(|slot| TENURES + slot as u64);
        // A reconciler whose status is `Running` is a candidate of every round, and it steps on tick rounds alone. One
        // that is down is a candidate of the first tick round at or after the round its restart is due in, where
        // `Fleet::reconcile_round` restarts it before it steps, and of no round before that one.
        let round = self.round;
        let tick = round.is_multiple_of(reconcile::TICK_ROUNDS);
        let running = |r: &usize| match self.reconcilers[*r].status {
            reconcile::Status::Running => true,
            reconcile::Status::Down { until } => tick && until <= round,
        };
        let reconcilers = (0..self.reconcilers.len())
            .filter(running)
            .map(|r| RECONCILERS + r as u64);
        let hosts = hosts.map(|member| member as u64);
        let mut values: Vec<u64> = hosts.chain(tenures).chain(reconcilers).collect();
        // A round with no runnable actor records `IDLE`, so a replay compares that round's set too.
        if values.is_empty() {
            values.push(IDLE);
        }
        let forced = draws.forced(draws::ACTORS, draws::Tag::Actor, &values, 0);
        self.draws = Some(draws);
        match forced {
            Ok(_) => {
                self.actor_turns += 1;
                true
            }
            Err(refusal) => {
                self.draw_refusal = Some(refusal);
                false
            }
        }
    }

    /// A tenure steps while its host runs.
    fn stepping(&self, slot: usize) -> bool {
        let member = match slot.checked_sub(self.cells.len()) {
            None => self.cells[slot].holder,
            Some(deposed) => self.deposed[deposed].1,
        };
        self.hosts.is_empty() || self.hosts[member].up == hosts::Up::Running
    }

    /// Ends each deposed tenure that withdrew as `serve` ends a `Deposed` exit ([`Fleet::tear_down`]), and records
    /// the rounds since its host resumed. The tenure's process is over: no rerun follows. A tenure whose host is
    /// paused waits for the resume, as its process runs nothing until then.
    fn withdraw(&mut self, live: &mut Live<'_>) {
        for index in 0..self.deposed.len() {
            if !self.stepping(self.cells.len() + index) {
                continue;
            }
            let (at, member) = self.deposed[index];
            let slot = &mut live[self.cells.len() + index];
            let Some(serving) = slot.take_if(|serving| serving.withdrawn) else {
                continue;
            };
            // The deposed tenure's process is over once its teardown returned the owner's parts: its
            // supervisor reads the end there, under the label of its exit, where its child is still the one
            // that tenure ran, by the handle its slot keeps. A kept owner's process runs on and reads no end.
            let exit = serving.duty_exit.clone();
            let exit = exit.unwrap_or(crate::host::Exit::Deposed);
            if self.tear_down(at, serving) {
                let child = self.deposed_children.get(&index).copied();
                self.end_deposed(member, at, child, &exit);
            }
            let resumed = self.resumed.iter().rev().find(|(of, _)| *of == member);
            let rounds = resumed.map_or(0, |&(_, round)| self.round - round);
            (self.log.withdrawals).push((self.cells[at].placement.shard.get(), rounds));
        }
    }

    /// One round: in a host scenario the hosts act first; then every live tenure whose host runs steps in slot
    /// order, each deposed tenure that withdrew closes, and each GET in flight collects. The episode's window closes
    /// once the recovering tenure's client session is active, or in a host scenario once every open loss is
    /// restored, before the round's GETs collect, so a GET that completes in that round counts outside the window.
    fn turn(&mut self, live: &mut Live<'_>) {
        if !self.hosts.is_empty() && !self.runnable(live) {
            return;
        }
        if self.repairs() {
            self.sample_roles();
        }
        if !self.hosts.is_empty() {
            self.degraded_round();
            self.host_round(live);
            if self.round.is_multiple_of(DUTY_VIEW_US / ROUND_US) {
                self.standby_waits();
                self.park_periods();
            }
        }
        self.unlink_ended(live);
        if self.repairs() {
            self.reconcile_round();
        }
        self.stall_land();
        self.publish_listings();
        self.advance_clocks(live);
        if self.config.scenario.serving() {
            self.serving_round(live);
        }
        self.stall_watch(live);
        self.ended_round(live);
        self.fail_metadata_write(live);
        self.device_errors(live);
        self.mute(live);
        self.ask_deposed(live);
        for (slot, serving) in live.iter_mut().enumerate() {
            if let Some(serving) = serving {
                if !self.stepping(slot) {
                    self.freeze_skipped(serving);
                    // The clock and the device of a paused host advance while its processes take no turn.
                    serving.pause(1);
                    serving.record_turn(serving.deposed());
                    continue;
                }
                if self.duty_waits(slot) {
                    // A latency charge holds the duties' next turn; the owner still polls and serves.
                    serving.step();
                    continue;
                }
                // An exit ends the duties' store work, which `Cell::close` records; the owner keeps its state for the
                // fleet's own close of the tenure.
                let _ = actors::duties(serving);
                self.charge_duties(slot);
                let cell =
                    (self.cells.iter_mut()).find(|cell| cell.placement.shard == serving.shard);
                note_capture(&mut cell.expect("the tenure's cell").world, serving);
            }
        }
        if self.config.scenario.serving() {
            self.serving_acks(live);
        }
        self.background_acks(live);
        self.background(live);
        self.hand_again();
        if !self.hosts.is_empty() {
            self.crash_handed(live);
            self.end_transferred(live);
            self.tear_down_ended(live);
        }
        if self.repairs() {
            self.settle_phase(live);
        }
        self.plant_views(live);
        if !self.deposed.is_empty() {
            self.withdraw(live);
        }
        self.note_lapses(live);
        self.round += 1;
        self.note_rises(live);
        let recovered = match self.hosts.is_empty() {
            true => (self.recovering.and_then(|at| live[at].as_ref()))
                .is_some_and(|serving| serving.client.state() == SessionState::Active),
            false => self.restored(live),
        };
        if recovered {
            self.window = false;
        }
        for flight in std::mem::take(&mut self.flights) {
            let Some(flight) = self.land_ended(live, flight) else {
                continue;
            };
            let served_by = live[flight.at].as_ref().map(|serving| serving.tenure);
            match served_by == Some(flight.get.tenure) {
                true => self.flights.push(flight),
                false => self.interrupt(flight),
            }
        }
    }

    fn land_ended(&mut self, live: &mut Live<'_>, mut flight: Flight) -> Option<Flight> {
        let sent_to = flight.get.tenure;
        let serving = live[flight.at].as_mut().filter(|s| s.tenure == sent_to);
        if let (None, Some(serving)) = (flight.get.ended, serving) {
            serving.observe(&mut self.cells[flight.at].world, &mut flight.get);
        }
        let Some(ended) = flight.get.ended else {
            return Some(flight);
        };
        self.land(flight, ended);
        None
    }

    fn land(&mut self, flight: Flight, ended: GetEnd) {
        use super::super::frame::Status::DeviceError;
        let whole = flight.whole();
        let got = Got {
            served: ended.outcome == Fetched::Complete && whole,
            missing: ended.outcome == Fetched::Missing,
            whole,
            failed: matches!(
                ended.outcome,
                Fetched::Failed(DeviceError) | Fetched::Incomplete(DeviceError)
            ),
        };
        let Flight {
            at,
            purpose,
            taken: _,
            excused,
            pages,
            loss,
            get,
        } = flight;
        if whole {
            self.admit(at, get.tenure, oracles::Admitted::Hit, pages);
        }
        if excused {
            self.log.left_out.taken += 1;
            return;
        }
        self.settle(at, (purpose, loss), got);
    }

    fn erroring(&self, at: usize) -> bool {
        (self.cells[at].erroring.iter()).any(|&until| self.round < until)
    }

    /// Fails, with an I/O error, every command the device of a cell under a window of device errors holds and has not
    /// executed, before the device's round, and counts each. Only commands of unfenced tenures on a running host are
    /// eligible for the injected fault: the fenced device of a deposed tenure completes each waiting command with
    /// Reservation Conflict, which a command that carries another fault refuses. Under [`Plant::ErrorsWithheld`] the
    /// window stays in force and the plant withholds the fault.
    fn device_errors(&mut self, live: &Live<'_>) {
        use crate::storage::device::DeviceStatus;
        use crate::storage::device::sim::{Fault, Stage};
        const EIO: i32 = 5;
        for (slot, serving) in live.iter().take(self.cells.len()).enumerate() {
            if !self.erroring(slot) || !self.stepping(slot) {
                continue;
            }
            let Some(serving) = serving else {
                continue;
            };
            if serving.fenced(serving.deposed()) {
                continue;
            }
            let ready = serving.control.ready(Stage::Execute);
            if self.config.planted(Plant::ErrorsWithheld) {
                self.planted |= !ready.is_empty();
                continue;
            }
            for token in ready {
                let failed = Fault::Status(DeviceStatus::Kernel(-EIO));
                if serving.control.try_fault(token, failed).is_ok() {
                    self.volumes.errored += 1;
                    self.cells[slot].errored += 1;
                }
            }
        }
    }

    /// When the target tenure steps unfenced, [`Fleet::fail_metadata_write`] injects `-EIO` before one pending
    /// write executes if its starting unit lies in a checkpoint slot or delta block.
    fn fail_metadata_write(&mut self, live: &Live<'_>) {
        use crate::storage::device::DeviceStatus;
        use crate::storage::device::sim::{Fault, Stage};
        const EIO: i32 = 5;
        let Some((at, tenure)) = self.metadata_fails else {
            return;
        };
        let serving = live[at].as_ref().filter(|serving| serving.tenure == tenure);
        let Some(serving) = serving.filter(|_| self.stepping(at)) else {
            return;
        };
        if serving.fenced(serving.deposed()) {
            return;
        }
        let metadata = records::FIRST_SLOT_UNIT..layout().units;
        let ready = serving.control.ready(Stage::Execute);
        let candidates = serving.control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            let [.., write, _, _, high, mid, low] = candidate.0;
            let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
            let failed = Fault::Status(DeviceStatus::Kernel(-EIO));
            if write == 1
                && metadata.contains(&unit)
                && serving.control.try_fault(token, failed).is_ok()
            {
                self.metadata_fails = None;
                return;
            }
        }
    }

    /// Ends `serving`, a tenure of cell `at`, as `serve` ends its process at an exit: the cell's close, then
    /// `serve::teardown`, which closes the owner and drains it inside [`TEARDOWN_ROUNDS`] while the drain's device
    /// rounds run and end with one more sample of the device (`Serving::tear_down`). Each INVALIDATE that the tenure
    /// held and no coverage page covers settles behind the drain ([`Cell::settle_removed`]). Lists the tenure in
    /// [`DutyLog::torn`] and returns whether the owner shut down with its parts returned. The close counts no
    /// withdrawal, whichever caller ends the tenure: `hosts::unscripted_exit` judges its exit. A host crash, an
    /// injected volume loss, a kill of the owner process ([`Fleet::kill`]), a load that did not open under a
    /// bring-up that reads `Live` and a fresh activation
    /// over an ended tenure whose host is paused end a tenure with the cell's close alone; a bring-up that ends
    /// short of `Live` ends with the cell's close and its release in [`settle_short`].
    fn tear_down(&mut self, at: usize, serving: Serving<'_>) -> bool {
        let uncovered = self.cells[at].close_ahead_of_drain(&serving, false);
        let tenure = serving.tenure;
        if at == hosts::DUTY_CELL && self.faulted.is_some_and(|(of, ..)| of == tenure) {
            self.faulted_withdrawal = withdrawn(serving.owner.authority_report());
        }
        let storage = serving.owner.storage();
        let durable = || storage.with_suffix(|log| log.durable()).ok();
        let before = durable();
        let served = serving.owner.authority_report().state == State::Serving;
        let fills = self.cells[at].world.journaled_fills(&serving);
        let shut = serving.tear_down(TEARDOWN_ROUNDS) && !self.kept_owner;
        let after = durable();
        let wrote = matches!((before, after), (Some(before), Some(after)) if after > before);
        let shard = self.cells[at].placement.shard.get();
        assert!(
            served || !wrote,
            "shard {shard}: the teardown of {tenure:?} raised the journal's durable prefix under an authority \
             that did not serve at the close"
        );
        if let Some(after) = after {
            self.cells[at].world.join_durable(&fills, after);
        }
        self.cells[at].settle_removed(tenure, uncovered);
        self.torn.push((shard, tenure, shut));
        shut
    }

    /// Drops each open loss's watch of cell `at`, whose current tenure ended: an ended tenure serves through no open
    /// loss.
    fn release_watches(&mut self, at: usize) {
        for open in &mut self.losses {
            if open.episode.before.iter().any(|sampled| sampled.at == at) {
                self.released.insert((open.id, at));
                open.episode.before.retain(|sampled| sampled.at != at);
            }
        }
    }

    /// Ends each shard's current tenure whose serving turn named a `Rerun`, a `Deposed` or a `Retire` exit, as `serve`
    /// does ([`Fleet::tear_down`]). A tenure with a GET in flight waits for the GET's outcome. Where every GET in
    /// flight at its cell is a loss's watch GET, the tenure waits [`EXIT_GET_ROUNDS`] rounds, and each watch GET
    /// still in flight then settles as interrupted ([`Fleet::interrupt`]). A `Stopped` exit keeps
    /// the tenure in its slot. After a `Retire` exit whose owner shut down, the process parks with the tenure's last
    /// status (`Fleet::park_retired`), which carries the flip request. After a `Rerun` exit, when the owner shut down
    /// and the shard record still names the tenure's host owner, the process's next incarnation is queued
    /// (`Fleet::reruns`): its role read and `host::recover`, which the host loop runs once every open loss has sent
    /// its drawn GETs and its host is not paused (`Fleet::rerun`, `Fleet::rerun_due`). A `Deposed` exit queues none:
    /// a later tenure owns the shard. A `Rerun` exit under a record that names another owner queues none either.
    /// Behind both the process is over where the owner shut down, and its supervisor reads the end at once
    /// ([`Fleet::end_process`]); a kept owner's process runs on, and its supervisor reads no end here. Each open
    /// loss drops its watch of the shard, which serves through no loss once
    /// its tenure ended. A tenure whose host is paused waits for the resume, as its process runs nothing until then;
    /// the run's end closes one still waiting uncounted. The cell's close counts no withdrawal for the tenure
    /// (`Settle::withdrawals`): its exit is in
    /// `DutyLog::exits`, and `Report::credit` fails first on an exit the scenario does not script
    /// (`hosts::unscripted_exit`), so the withdrawn rule judges the tenures whose duties named no such exit. A
    /// deposed tenure in a slot past the cells ends through [`Fleet::withdraw`].
    fn tear_down_ended(&mut self, live: &mut Live<'_>) {
        let ended: Vec<usize> = (0..self.cells.len())
            .filter(|&at| live[at].as_ref().is_some_and(awaits_teardown) && self.stepping(at))
            .collect();
        // A wait belongs to the tenure that opened it, for as long as that tenure holds its slot under its exit.
        self.exit_waits.retain(|at, (tenure, _)| {
            let holds = |serving: &Serving<'_>| serving.tenure == *tenure;
            ended.contains(at) && live[*at].as_ref().is_some_and(holds)
        });
        for at in ended {
            if self.recovering == Some(at) || self.rising_at(at) {
                continue;
            }
            if self.flights.iter().any(|flight| flight.at == at) {
                let tenure = live[at].as_ref().expect("the ended tenure").tenure;
                let (_, since) = *(self.exit_waits.entry(at)).or_insert((tenure, self.round));
                let watch = |flight: &Flight| {
                    matches!(flight.purpose, Purpose::Neighbour | Purpose::Beside)
                };
                let mut here = self.flights.iter().filter(|flight| flight.at == at);
                if !here.all(watch) || self.round < since.saturating_add(EXIT_GET_ROUNDS) {
                    continue;
                }
                let (cut, kept): (Vec<Flight>, Vec<Flight>) = std::mem::take(&mut self.flights)
                    .into_iter()
                    .partition(|flight| flight.at == at);
                self.flights = kept;
                for flight in cut {
                    self.interrupt(flight);
                }
            }
            self.exit_waits.remove(&at);
            let serving = live[at].take().expect("the ended tenure");
            let rerun = (serving.duty_exit.clone())
                .filter(|exit| matches!(exit, crate::host::Exit::Rerun(_)));
            let retire = (serving.duty_exit.clone())
                .filter(|exit| matches!(exit, crate::host::Exit::Retire(_)));
            // The process's last status is the one its owner holds at the exit, flip flag included.
            let member = self.cells[at].holder;
            let t = self.detector_now() + self.agent_phase(member);
            let flat = self.config.planted_at(Plant::FlatProgress, member);
            let last = retire
                .is_some()
                .then(|| self.serving_status(&serving, (at, member), t, flat));
            let tenure = serving.tenure;
            let exit = serving.duty_exit.clone();
            let shut = self.tear_down(at, serving);
            // The supervisor reads the end of the tenure's process under the label of the exit its turn named,
            // once the teardown returned the owner's parts: at once behind a `Deposed` exit, which no next
            // incarnation follows, and behind every other exit at the process's next start, or below where a
            // `Rerun` exit queues none. A kept owner's process runs on, and nothing is noted for it.
            if shut {
                self.note_torn(member, at, exit.as_ref());
            }
            self.release_watches(at);
            // A kept owner holds its custody: `serve` returns it as `Served::Kept`, and its process neither parks nor
            // reruns. The fleet's device double needs no proven stop, so the kept owner drops here.
            if let Some(exit) = retire.filter(|_| shut) {
                self.park_retired((at, member), &exit, last);
            }
            let owns = self.record_now(at).owner == self.topology.members[member].host;
            match rerun.filter(|_| shut) {
                // The tenure's process ended at its exit, and the queued rerun is its next incarnation. The
                // rerun's turn may drop it, and the record may come to name the host standby ahead of that
                // turn: the child is marked ended here, so the wait the host then runs takes a start of its
                // own and no period runs under the child that exited.
                Some(exit) if owns => {
                    self.note_waited(member, at, &exit);
                    let displaced = self.reruns.insert(at, (member, tenure, self.round));
                    self.log.rerun_displaced += u32::from(displaced.is_some());
                }
                // A rerun under a record that names another owner queues no next incarnation: the process is
                // over, and its supervisor reads the end at once.
                Some(exit) => self.end_process(member, at, &exit),
                None => {}
            }
        }
    }

    /// Whether a tenure on a running host waits for the next turn to end it: a shard's current tenure that named an
    /// exit `Fleet::tear_down_ended` tears down, or a deposed tenure in a slot past the cells that withdrew, which
    /// `Fleet::withdraw` tears down. The host loop takes one more turn while either waits, so its run ends with
    /// each such tenure torn down and listed. A tenure on a paused host holds no run open: its teardown waits for
    /// the resume. A deposed tenure that has not withdrawn holds none either: the run's end counts it unwithdrawn.
    fn ending(&self, live: &Live<'_>) -> bool {
        let waits = |slot: usize, serving: &Serving<'_>| match slot < self.cells.len() {
            true => awaits_teardown(serving),
            false => serving.withdrawn,
        };
        let mut slots = live.iter().enumerate();
        slots.any(|(slot, serving)| {
            serving.as_ref().is_some_and(|serving| waits(slot, serving)) && self.stepping(slot)
        })
    }

    fn settle(&mut self, at: usize, (purpose, loss): (Purpose, Option<usize>), got: Got) {
        let Got {
            served,
            missing,
            whole,
            failed,
        } = got;
        assert!(
            whole || !served,
            "a served GET surfaced its object's whole bytes"
        );
        assert!(!(missing && whole), "a missed GET surfaced no byte");
        match purpose {
            Purpose::Sweep => {
                self.swept += u32::from(served);
                self.swept_missing += u32::from(missing);
                self.swept_whole += u32::from(whole);
                self.swept_failed += u32::from(failed);
            }
            Purpose::Degraded => self.served(at, (served, missing)),
            Purpose::Background => self.cycles.work.served += u32::from(served),
            Purpose::Neighbour | Purpose::Beside => {
                let rising = self.rises.iter().any(|rise| {
                    rise.at != at
                        && rise.active_at.is_none()
                        && self.cells[rise.at].holder == rise.member
                });
                self.neighbours.push(Settled {
                    at,
                    round: self.round,
                    served,
                    inside: self.window || rising,
                    beside: purpose == Purpose::Beside,
                    loss,
                });
                self.log.served_beside_load += u32::from(served && self.loads_beside(at));
            }
        }
    }

    /// Offers a GET of object `n` to the shard's client. A client with no session or no bound route settles the
    /// GET unserved.
    ///
    /// # Panics
    ///
    /// On local request or receive pressure: [`bounds::requests`] keeps an episode's GETs within one peer's
    /// allowance and a sweep holds one GET in flight, so pressure is a driver defect and no answer of the shard.
    fn send(&mut self, live: &mut Live<'_>, at: usize, n: u8, purpose: Purpose) {
        if self.refuse_sweep == Some(n) && matches!(purpose, Purpose::Sweep) {
            return self.settle(at, (purpose, self.watching), Got::default());
        }
        if self.fence_sweep == Some((at, n)) && matches!(purpose, Purpose::Sweep) {
            self.end_owner_entry(at);
            return self.settle(at, (purpose, self.watching), Got::default());
        }
        let next = (self.sweep_waits.iter())
            .position(|&(of, _)| of == n && matches!(purpose, Purpose::Sweep));
        let wait_us = next.map_or(30_000_000, |next| self.sweep_waits.remove(next).1);
        let pages = self.page_counts(at);
        let mut known = self.cells[at].world.objects.iter();
        let known = known.find(|object| object.n == n);
        let labels = known.map_or_else(|| vec![first(n)], super::Object::labels);
        let serving = live[at].as_mut().expect("a request's shard serves");
        let now = serving.turn * ROUND_US;
        match (serving.client).get(object_key(n), 1 << 16, 1 << 20, now, wait_us) {
            Ok(id) => self.flights.push(Flight {
                at,
                purpose,
                taken: purpose == Purpose::Neighbour && !self.stepping(at),
                excused: false,
                pages,
                loss: self.watching,
                get: GetRecord::new(id, (n, &labels), serving),
            }),
            Err(GetRefused::NoSession | GetRefused::Unrouted) => {
                self.settle(at, (purpose, self.watching), Got::default())
            }
            Err(pressure) => panic!(
                "shard {}: the client refused the driver's GET locally: {pressure:?}",
                self.shard_of(at)
            ),
        }
    }

    fn end_owner_entry(&self, at: usize) {
        let record = self.cells[at].record_read();
        let key = Key::Volume(record.active);
        let item = self.store.0.borrow().current(&key).cloned();
        let item = item.expect("the shard's volume record");
        let mut ended = VolumeRecord::decode(&item.value).expect("a volume record");
        let mut events = ended.events.iter_mut();
        let attach = events.rfind(|event| event.host == record.owner);
        attach.expect("the owner's attach").kind = crate::failover::records::EventKind::Ended;
        let write = Write::Exact {
            expect: item.version,
            value: ended.encode(),
        };
        let committed = Store::write(&mut self.store.clone(), &key, &write);
        assert!(matches!(committed, Outcome::Committed(_)), "{committed:?}");
    }

    fn stalled(&self, at: Option<usize>, waited: &'static str) -> Stopped {
        Stopped::Stalled(Stall {
            identity: self.config.identity(),
            shard: at.map(|at| self.cells[at].placement.shard.get()),
            waited,
            round: self.round,
        })
    }

    /// Takes turns while `pending` holds, `Fleet::wait` turns at most, and accepts a condition its last turn
    /// met.
    ///
    /// # Errors
    ///
    /// `Stopped::Stalled`, naming `shard` and `waited`, when `pending` still holds after the last turn.
    ///
    /// `Stopped::Choice`, with the refusal, when a turn's runnable-actor decision or its reconciler-order decision
    /// was refused; the wait takes no turn after that one.
    fn turns_while(
        &mut self,
        live: &mut Live<'_>,
        (shard, waited): (Option<usize>, &'static str),
        pending: impl Fn(&Self, &Live<'_>) -> bool,
    ) -> Result<(), Stopped> {
        let mut turns = 0;
        while pending(self, live) {
            if turns == self.wait {
                return Err(self.stalled(shard, waited));
            }
            self.turn(live);
            // A refused decision stops the run: a runnable-actor refusal before any actor of the round stepped, a
            // reconciler-order refusal before the round's reconcilers stepped.
            if let Some(refusal) = self.draw_refusal.take() {
                return Err(Stopped::Choice(refusal));
            }
            turns += 1;
        }
        Ok(())
    }

    fn drain(&mut self, live: &mut Live<'_>) -> Result<(), Stopped> {
        self.turns_while(live, (None, "a GET's outcome"), |fleet, live| {
            (fleet.flights.iter()).any(|flight| fleet.awaited(live, flight))
        })
    }

    fn answers(&self, live: &Live<'_>, at: usize) -> bool {
        let serves = |serving: &Serving<'_>| serving.owner.authority_state() == State::Serving;
        self.stepping(at) && live[at].as_ref().is_some_and(serves)
    }

    fn serves(&self, live: &Live<'_>, at: usize) -> bool {
        self.windowed(live, at) && !self.attach_ended(at)
    }

    fn windowed(&self, live: &Live<'_>, at: usize) -> bool {
        let cell = &self.cells[at];
        let serves = |serving: &Serving<'_>| serves(cell, serving, &cell.record_read());
        self.stepping(at) && live[at].as_ref().is_some_and(serves)
    }

    fn attach_ended(&self, at: usize) -> bool {
        let (cell, record) = (&self.cells[at], self.cells[at].record_read());
        let named = owners::tenure_at(crate::failover::retire::Target::of(&record));
        cell.fenced_tenure(named, &record)
    }

    fn awaited(&self, live: &Live<'_>, flight: &Flight) -> bool {
        !flight.taken || self.answers(live, flight.at)
    }

    fn lapsed(&self, live: &Live<'_>, at: usize) -> bool {
        let (Some(serving), Some(paused)) = (&live[at], self.cells[at].paused) else {
            return false;
        };
        let withdrew = serving.owner.authority_state() == State::Withdrawn;
        let closed = paused.lapsed && !in_window(serving);
        paused.tenure == serving.tenure
            && (paused.renews() && (paused.ended || closed) || paused.ended && withdrew)
    }

    fn owed(&self, live: &Live<'_>, at: usize, due: u64) -> bool {
        let withdrew = |serving: &Serving<'_>| serving.owner.authority_state() == State::Withdrawn;
        let returns = !live[at].as_ref().is_some_and(withdrew);
        (self.cells[at].paused).is_some_and(|paused| due < paused.stopped)
            && (!self.stepping(at) || returns && self.lapsed(live, at))
    }

    fn renewed(&self, live: &Live<'_>, at: usize) -> bool {
        let on_time = |serving: &Serving<'_>| {
            let authority = serving.owner.authority_report();
            let age = authority.report_age_us.unwrap_or(0);
            authority.refusal.is_none() && age <= RENEW_ROUNDS * ROUND_US
        };
        self.serves(live, at) && live[at].as_ref().is_some_and(on_time)
    }

    fn note_lapses(&mut self, live: &Live<'_>) {
        for at in 0..self.cells.len() {
            let Some(mut paused) = self.cells[at].paused else {
                continue;
            };
            let serving = live[at].as_ref().filter(|of| of.tenure == paused.tenure);
            let closed = serving.is_some_and(|serving| {
                serving.owner.authority_state() == State::Serving && !in_window(serving)
            });
            let (records, record) = (&self.cells[at].world.records, self.cells[at].record_read());
            let fenced = super::fenced_at(records, paused.tenure, &record, Some(paused.host));
            let ended = fenced.is_some();
            let resumed = paused.resumed;
            if resumed.is_none_or(|round| round == self.round && round > paused.stopped) {
                let (lapses, ends) = (paused.open && closed, paused.attached && ended);
                paused.lapsed |= lapses;
                paused.ended |= ends;
                let of =
                    |flight: &&mut Flight| (flight.at, flight.get.tenure) == (at, paused.tenure);
                for flight in self.flights.iter_mut().filter(of) {
                    flight.excused |= flight.taken && (lapses || ends);
                }
            }
            (paused.open, paused.attached) = (paused.open && !closed, paused.attached && !ended);
            paused.ran = paused.ran.map(|ran| ran + u64::from(self.stepping(at)));
            let over = serving.is_none() || self.renewed(live, at);
            self.cells[at].paused = (!over).then_some(paused);
        }
    }

    fn mute(&self, live: &mut Live<'_>) {
        if let Some((at, round)) = self.unsessioned
            && round == self.round - self.host_start
            && let Some(serving) = &mut live[at]
        {
            let now = serving.time();
            serving.client.sessions_mut().end_sessions();
            serving.client.session(now);
        }
        if let Some((at, rounds)) = &self.muted
            && let Some(serving) = &live[*at]
        {
            let muted = rounds.contains(&(self.round - self.host_start));
            let full = crate::storage::device::RefusalReason::QueueFull;
            serving.registry.borrow_mut().refuse = muted.then_some(full);
        }
        let deposed = live.iter_mut().skip(self.cells.len()).flatten();
        for serving in deposed.filter(|of| self.foreign.is_some() && of.flips.is_empty()) {
            serving.note_flip(Some(serving.owner.tenure().target()));
            serving.note_flip(self.foreign);
        }
    }

    /// [`Fleet::drain`] of every GET but the drawn cycles' background ones.
    fn drain_foreground(&mut self, live: &mut Live<'_>) -> Result<(), Stopped> {
        self.turns_while(live, (None, "a GET's outcome"), |fleet, live| {
            (fleet.flights.iter())
                .any(|flight| flight.purpose != Purpose::Background && fleet.awaited(live, flight))
        })
    }

    fn turns_until(
        &mut self,
        live: &mut Live<'_>,
        (at, waited): (usize, &'static str),
        done: impl Fn(&Serving<'_>) -> bool,
    ) -> Result<(), Stopped> {
        self.turns_while(live, (Some(at), waited), |_, live| {
            !done(live[at].as_ref().expect("a recovering tenure"))
        })
    }

    /// One recovery of cell `at`. After a crash it follows the episode `Fleet::crash` opens. The owner stays down
    /// `DOWN_ROUNDS` rounds, in which the episode's GETs go out, and `Fleet::restart` then brings it back. Every
    /// exit of a crash episode closes its window, drains the GETs in flight and then records what each
    /// neighbour's records, route and authority did since the crash. A tenure whose client session opened then
    /// sweeps and is recorded; a recovery that ended in a blocker or in the silent plant records no `Recovered`
    /// and leaves `live[at]` empty.
    fn recover<'w>(
        &mut self,
        live: &mut Live<'w>,
        ground: (&'w Grounds, &'w Pools<'w>),
        (at, after_crash): (usize, bool),
        draws: &mut Draws,
    ) -> Result<(), Stopped> {
        let config = self.config;
        let episode = match after_crash {
            true => Some(self.crash(live, at, draws)?),
            false => None,
        };
        let dropped = episode.as_ref().is_some_and(|episode| episode.dropped);
        let crashed = self.round;
        let mut refusing = after_crash && config.planted_at(Plant::NeighborRefusal, at);
        for round in 0..DOWN_ROUNDS {
            let due = episode.iter().flat_map(|episode| &episode.due);
            for due in due.filter(|due| due.round == round) {
                if std::mem::take(&mut refusing) {
                    let serving = live[due.at].as_mut().expect("a serving neighbour");
                    let mut turn = cell_turn(&mut self.flights, due.at);
                    let world = &mut self.cells[due.at].world;
                    let dropped =
                        drop_from_ram(serving, due.n, &mut |serving| turn(world, serving));
                    self.planted |= dropped;
                }
                self.cells[due.at].requested.push(due.n);
                self.send(live, due.at, due.n, Purpose::Neighbour);
            }
            self.turn(live);
        }
        let tenure = self.restart(live, ground, (at, after_crash))?;
        let rounds = self.round - crashed;
        (self.window, self.recovering) = (false, None);
        self.drain(live)?;
        if let Some(episode) = episode {
            self.watch(live, &episode);
        }
        let Some(tenure) = tenure else {
            return Ok(());
        };
        self.recovered(live, at, tenure, rounds, (after_crash, dropped))
    }

    /// Starts cell `at`'s crash episode. A live tenure drops without quiesce, which counts one crash and opens
    /// the episode's window. The episode's GETs are drawn among the shards that serve, whether or not a tenure
    /// dropped.
    fn crash(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        draws: &mut Draws,
    ) -> Result<Episode, Refusal> {
        assert!(
            self.flights.is_empty(),
            "a recovery ends with no GET in flight"
        );
        let dropped = live[at].take();
        if let Some(serving) = &dropped {
            self.cells[at].close(serving, true);
            self.crashes += 1;
            self.window = true;
        }
        // A tenure whose serving duties ended at an exit serves through no crash episode.
        let before: Vec<Sampled> = (live.iter().enumerate())
            .filter(|(_, serving)| (serving.as_ref()).is_some_and(|s| s.duty_exit.is_none()))
            .map(|(other, _)| self.sample(live, other))
            .collect();
        let due = self.draw_gets(&before, draws)?;
        Ok(Episode {
            dropped: dropped.is_some(),
            before,
            due,
        })
    }

    /// Draws each GET of an episode among the serving shards of `before`: a shard, a down round, and an object
    /// outside every acknowledged INVALIDATE of that shard.
    fn draw_gets(&self, before: &[Sampled], draws: &mut Draws) -> Result<Vec<Due>, Refusal> {
        let mut due = Vec::new();
        if before.is_empty() {
            return Ok(due);
        }
        let serving: Vec<u64> = (before.iter())
            .map(|neighbor| self.shard_of(neighbor.at))
            .collect();
        let rounds: Vec<u64> = (0..DOWN_ROUNDS).collect();
        for _ in 0..self.config.requests {
            let other = before[draws.pick(draws::NEIGHBOUR, Tag::Shard, &serving)?].at;
            let round = draws.value(draws::ROUND, Tag::Round, &rounds)?;
            let invalidated = &self.cells[other].invalidated;
            let objects: Vec<u64> = self
                .held_objects(other)
                .filter(|n| !invalidated.contains(n))
                .map(u64::from)
                .collect();
            let n = draws.value(draws::OBJECT, Tag::Object, &objects)? as u8;
            due.push(Due {
                round,
                at: other,
                n,
            });
        }
        Ok(due)
    }

    /// Restarts cell `at`'s owner through an incarnation of the production owner process (`owners::incarnate`), which
    /// reads its role and runs `host::recover`, and brings its tenure up over `ground` (`Fleet::rise`) with the client
    /// session open. Returns the tenure whose session opened. A refused restart or a load that did not open reports a
    /// blocker and returns `None` with `live[at]` empty, and the silent plant returns `None` with no blocker.
    /// `Cell::blocked` describes this restart alone.
    fn restart<'w>(
        &mut self,
        live: &mut Live<'w>,
        ground: (&'w Grounds, &'w Pools<'w>),
        (at, after_crash): (usize, bool),
    ) -> Result<Option<Tenure>, Stopped> {
        let cell = &mut self.cells[at];
        cell.blocked = false;
        if after_crash && self.config.planted_at(Plant::SilentBlocker, at) {
            self.planted = true;
            return Ok(None);
        }
        let (member, pair) = (cell.placement.owner, cell.pair);
        let mut local = owners::OwnerLocal(Stored(cell.local.0.clone()), cell.hold.clone());
        let mut client = crate::storage::store_tests::client(&self.store);
        let mut plane = crate::failover::fresh::tests::plane();
        let mut refusals = crate::failover::fresh::Refusals::default();
        let sources = (&mut local, &mut plane, &mut refusals);
        let of = self.topology.members[member];
        let cell = (&self.cells[at], of, pair);
        let started = self.start(member, at);
        let incarnation = owners::incarnate(cell, started, ground.0, &mut client, sources);
        self.note_ended(member, at, &incarnation);
        match incarnation {
            owners::Incarnation::Tenure(tenure, control, now) => {
                match self.rise(live, ground, (at, pair), (*tenure, control, now)) {
                    Some(_) => self.serve_opened(live, at),
                    None => Ok(None),
                }
            }
            owners::Incarnation::Ended(exit, refusal) => {
                let flip = matches!(exit, crate::host::Exit::Retire(_));
                self.cells[at].refuse(owners::blocker(&exit, refusal), flip);
                Ok(None)
            }
            owners::Incarnation::Waits(role) => {
                self.cells[at].refuse(format!("{role:?}"), false);
                Ok(None)
            }
            owners::Incarnation::Unread(error) => {
                self.cells[at].refuse(format!("{error:?}"), false);
                Ok(None)
            }
        }
    }

    /// Runs the bootstrap of the tenure [`Fleet::rise`] put into `live[at]`, activates its load ([`Fleet::opened`]) and
    /// opens its client session, taking turns until each is done. Returns the tenure whose session opened; a load
    /// that did not open reports a blocker and returns `None` with `live[at]` empty.
    fn serve_opened(&mut self, live: &mut Live<'_>, at: usize) -> Result<Option<Tenure>, Stopped> {
        let tenure = live[at].as_ref().expect("the rising tenure").tenure;
        self.recovering = Some(at);
        self.turns_until(live, (at, "the bootstrap"), |serving| {
            serving.rising.is_none() && !serving.owner.readiness().initializing()
        })?;
        if !self.opened(live, at) {
            return Ok(None);
        }
        self.turns_until(live, (at, "the client session"), |serving| {
            serving.client.state() == SessionState::Active
        })?;
        self.recovering = None;
        Ok(Some(tenure))
    }

    /// Activates the load of cell `at`'s tenure, whose bootstrap left its initializing states, arms its serving
    /// duties and asks for its client session. Returns whether the load opened; one that did not reports a blocker
    /// and its charge, and leaves `live[at]` empty.
    ///
    /// The load's source is the one the tenure carries, as in the product, where a restart or takeover builds a
    /// warm source exactly when the shard record it read names a checkpoint (`WarmSource::new`): a tenure that
    /// carries one loads from it with no device write, and a tenure that carries none attaches cold. A fresh
    /// activation's tenure carries none, and neither does a restart's or a takeover's over a replacement volume no
    /// tenure has published a checkpoint on. `activate` checks the device's write count against that source.
    fn opened(&mut self, live: &mut Live<'_>, at: usize) -> bool {
        let host = self.topology.members[self.cells[at].holder].host;
        let cell = &mut self.cells[at];
        let serving = live[at].as_mut().expect("the recovered tenure");
        let tenure = serving.tenure;
        let source = match serving.restores {
            Some(_) => Source::Named,
            None => Source::Cold,
        };
        let outcome = activate(&mut cell.world, serving, source);
        let short = match &serving.risen {
            Some(crate::host::serve::Rising::Short(exit)) => Some(exit.clone()),
            _ => None,
        };
        if outcome != MetadataOutcome::Open || short.is_some() {
            let serving = live[at].take().expect("the recovered tenure");
            let cell = &mut self.cells[at];
            let (read, pass, _) = device_reads(serving.control.capture());
            let charge = Charge {
                host,
                share: share_of(serving.storage),
                load: (serving.owner.recovery_report().io_peak_bytes).max(read),
                pass,
            };
            // The close counts the flip request the authority carries. A bring-up that parks `Retire` with no such
            // request, over a volume of another build's format, is the shard's request as well.
            let withdrawn = serving.owner.authority_report().flip.is_some();
            cell.close(&serving, false);
            let blocker = match (outcome, &short) {
                (MetadataOutcome::Open, Some(exit)) => format!("{exit:?}"),
                _ => format!("{outcome:?}"),
            };
            let requested = !withdrawn && matches!(short, Some(crate::host::Exit::Retire(_)));
            cell.flip_requests += usize::from(requested);
            cell.blockers.push(blocker);
            cell.blocked = true;
            cell.charges.push(charge);
            let own = |event: &super::Event| matches!(event, super::Event::Unread { tenure: of, .. } if *of == tenure);
            let unread = cell.world.events.iter().any(own);
            if unread && self.opens_short {
                use crate::storage::checkpoint::{PLANT, Plant};
                PLANT.set(Some(Plant::OneShort));
            }
            let unformatted = outcome == MetadataOutcome::Unformatted;
            let ended = match short {
                _ if unread => BringUp::Unread,
                Some(crate::host::Exit::Held { .. }) if unformatted => BringUp::Unlabeled,
                _ => BringUp::Refused,
            };
            self.brought_up(at, tenure, ended);
            // The bring-up that ended short of `Live` goes to its one cold fallback and its release with the
            // owner its last turn left; a load that did not open under a bring-up that reads `Live` drops.
            if let Some(exit) = short {
                self.fall_back(at, serving, exit);
            }
            if self.recovering == Some(at) {
                self.recovering = None;
            }
            return false;
        }
        let holder = self.topology.members[cell.holder];
        let holder = holder_on(cell.placement.volume, holder.host, holder.instance);
        serving.duties = Some(Box::new(self.duties_of(at, serving, holder)));
        self.planted |= self.config.planted_at(Plant::Unlisted, at)
            || self.config.planted(Plant::ListingWithheld);
        self.arm_duties(at, tenure);
        let serving = live[at].as_mut().expect("the recovered tenure");
        serving.client.session(serving.turn * ROUND_US);
        self.brought_up(at, tenure, BringUp::Opened);
        true
    }

    fn brought_up(&mut self, at: usize, tenure: Tenure, ended: BringUp) {
        let mut entries = self.activations.iter_mut();
        let entry = entries.find(|(of, named, ..)| (*of, *named) == (at, tenure));
        entry.expect("an activated tenure").3 = ended;
    }

    /// The cold fallback and the release of cell `at`'s bring-up that ended with `Rising::Short(exit)`, through
    /// [`settle_short`] over the store client the holder's owner process supplies. The store's committed history
    /// decides whether the drop happened. A committed drop is the version directly after the record the shard held
    /// at the call: it clears that record's checkpoint, cut and ancestry, keeps every other field and names the
    /// refusing tenure. A `Dropped` reply leaves that version, and so does a `Refused` reply whose write committed.
    /// The supervisor of the bring-up's process reads its end under `exit`'s label ([`Fleet::note_exit`]).
    fn fall_back(&mut self, at: usize, serving: Serving<'_>, exit: crate::host::Exit) {
        use crate::host::fallback::Fallback;
        let member = self.cells[at].holder;
        let cause = serving.owner.recovery_report().warm.cause;
        let (tenure, restores) = (serving.tenure, serving.restores);
        let before = self.cells[at].history(&self.store);
        let planted = (self.clock_clear == Some(at)).then_some(self.cells[at].placement.shard);
        let of = self.topology.members[member];
        let run = self.run_or_start(member, at);
        self.note_exit(member, at, &exit);
        let ended = exit.clone();
        let short = Short {
            exit,
            holder: holder_on(self.cells[at].placement.volume, of.host, of.instance),
            run,
            wire: self.wire(member, at),
            planted,
        };
        let mut recovery = self.cells[at].marked(of.host);
        let first = self.store.0.borrow().received() + 1;
        let fallback = match self.hosts.is_empty() {
            true => {
                let mut client = crate::storage::store_tests::client(&self.store);
                settle_short(serving, short, (&mut client, &mut recovery))
            }
            false => {
                let arm = self.faults.restart_arms.remove(&member);
                let mut client = self.owner_client(member, at);
                self.faults
                    .restart_arms
                    .extend(arm.map(|arm| (member, arm)));
                settle_short(serving, short, (&mut client, &mut recovery))
            }
        };
        self.cells[at].mark(of.host, recovery);
        let sent = first..=self.store.0.borrow().received();
        self.park_on_device((at, member), run, &ended);
        if !matches!(fallback, Fallback::Dropped(_) | Fallback::Refused(_)) {
            return;
        }
        let Some(named) = before.last().copied() else {
            assert!(
                !matches!(fallback, Fallback::Dropped(_)),
                "a drop committed for a shard whose store history held no record at the call"
            );
            return;
        };
        let attempt = Attempt {
            at,
            member,
            base: before.len(),
            named,
            tenure,
            restores,
            cause,
            sent,
        };
        let settled = self.settle_drop(&attempt);
        if let Fallback::Dropped(read) = &fallback {
            let committed = (self.drops.last()).map(|drop| (drop.shard, drop.version));
            let cleared = self.cells[at].committed_at(&self.store, attempt.base);
            let cleared = cleared.map(|(record, _)| record);
            assert_eq!(
                (settled, committed, cleared.as_ref()),
                (
                    Some(true),
                    Some((named.shard, read.version().get())),
                    Some(read.value())
                ),
                "a drop the store answered left its version"
            );
        }
        if settled.is_none() {
            self.attempts.push(attempt);
        }
    }

    /// Credits the version at the attempt's position only when a write the store received during that attempt's
    /// call committed it.
    fn settle_drop(&mut self, attempt: &Attempt) -> Option<bool> {
        let Attempt { at, member, .. } = *attempt;
        let cell = &mut self.cells[at];
        let (record, version) = cell.committed_at(&self.store, attempt.base)?;
        let named = &attempt.named;
        let key = Key::Shard(cell.placement.shard);
        let writer = self.store.0.borrow().writer(&key, attempt.base);
        let committed = writer.is_some_and(|serial| attempt.sent.contains(&serial))
            && named.checkpoint.is_some()
            && named.checkpoint == attempt.restores
            && record == hosts::emptied(named);
        if !committed {
            return Some(false);
        }
        let tenure = owners::tenure_at(crate::failover::retire::Target::of(&record));
        assert_eq!(
            (tenure, record.owner),
            (attempt.tenure, self.topology.members[member].host),
            "the drop cleared a record of the issuing owner's tenure"
        );
        let checkpoint = attempt
            .restores
            .expect("a warm source named the dropped checkpoint");
        let cause = match attempt.cause.expect("a dropped load recorded its cause") {
            crate::storage::LoadCause::Saved => crate::oracle::LoadCause::Saved,
            crate::storage::LoadCause::Limit => crate::oracle::LoadCause::Limit,
            crate::storage::LoadCause::Clock => crate::oracle::LoadCause::Clock,
            crate::storage::LoadCause::Later => {
                panic!("a drop committed behind a slot of a later version")
            }
        };
        cell.world.record_drop(tenure, checkpoint, cause);
        cell.dropped = true;
        self.drops.push(Dropped {
            shard: record.shard,
            tenure,
            checkpoint,
            version,
            cause,
        });
        self.refuse_first((at, member), (self.round, false));
        Some(true)
    }

    pub(super) fn settle_attempts(&mut self) {
        let attempts = std::mem::take(&mut self.attempts);
        for attempt in attempts {
            if self.settle_drop(&attempt).is_none() {
                self.attempts.push(attempt);
            }
        }
    }

    fn refuse_first(&mut self, process: (usize, usize), ended: (u64, bool)) {
        self.refused.insert(process, ended);
        self.recurred.remove(&process);
        self.rerun_starts.remove(&process);
    }

    /// The volumes whose record reads `Active` while no shard record names them active or spare, read without a store
    /// request. Every configured shard's record and every volume record must be stored, decode and sit under its own
    /// key, and no shard record of another shard may stand; a run that breaks that stops here.
    fn stranded(&self) -> Vec<crate::failover::records::VolumeId> {
        use crate::failover::records::{VolumeRecord, VolumeState};
        let store = self.store.0.borrow();
        for key in store.keys() {
            if let Key::Shard(shard) = key {
                let known = (self.cells.iter()).any(|cell| cell.placement.shard == *shard);
                assert!(known, "a shard record of an unknown shard {shard:?}");
            }
        }
        let named: Vec<crate::failover::records::VolumeId> = (self.cells.iter())
            .map(|cell| {
                let key = Key::Shard(cell.placement.shard);
                let item = store.current(&key).expect("each shard's record");
                let record = ShardRecord::decode(&item.value).expect("a shard record that decodes");
                assert_eq!(
                    record.shard, cell.placement.shard,
                    "a shard record under its key"
                );
                record
            })
            .flat_map(|record| [Some(record.active), record.spare.map(|(volume, _)| volume)])
            .flatten()
            .collect();
        let volumes = (store.keys()).filter_map(|key| match key {
            Key::Volume(volume) => Some(*volume),
            _ => None,
        });
        let records = volumes.map(|volume| {
            let item = store
                .current(&Key::Volume(volume))
                .expect("a stored volume record");
            let record = VolumeRecord::decode(&item.value).expect("a volume record that decodes");
            assert_eq!(record.volume, volume, "a volume record under its key");
            record
        });
        let records: Vec<VolumeRecord> = records.collect();
        (records.into_iter())
            .filter(|record| record.state == VolumeState::Active && !named.contains(&record.volume))
            .map(|record| record.volume)
            .collect()
    }

    /// In a store-result scenario, queues the scenario's fault for the first tenure of [`hosts::DUTY_CELL`], `tenure`:
    /// the duties' writes before the faulted one pass, and the faulted write times out, committing or not. The
    /// page-regression scenario also makes the duties' next coverage-page read of the cell's shard stale. A regression
    /// scenario's withdrawal of `tenure` for the regression is not counted ([`Cell::close`]).
    fn arm_duties(&mut self, at: usize, tenure: Tenure) {
        use crate::storage::store::sim::Arm;
        let timeout = match self.config.scenario {
            Scenario::StoreUnknown(cell) => Some((cell.write, cell.commit)),
            Scenario::PageRegressed => Some((hosts::DutyWrite::Page, true)),
            Scenario::RecordRegressed | Scenario::RecordNamespace => None,
            _ => return,
        };
        if at != hosts::DUTY_CELL || self.faulted.is_some() {
            return;
        }
        if let Some((write, commit)) = timeout {
            let mut faults = self.faults.store.borrow_mut();
            for _ in 0..write.before() {
                faults.arm_write(duty_actor(at), Arm::Pass);
            }
            faults.arm_write(duty_actor(at), Arm::Timeout { commit });
        }
        if self.config.scenario == Scenario::PageRegressed {
            self.stale_read
                .aim(self.cells[at].placement.shard, Stale::Page);
        }
        self.faulted = Some((tenure, 0, None));
    }

    /// The coverage pages' acknowledged commits of cell `at`'s shard: the writes the store answered `Committed`, so a
    /// commit whose reply was unknown is not counted.
    fn page_commits(&self, at: usize) -> usize {
        let shard = self.cells[at].placement.shard;
        let store = self.store.0.borrow();
        (store.replied.iter())
            .filter(|(key, _)| matches!(key, Key::Page(of, _) if *of == shard))
            .map(|(_, replied)| replied)
            .sum()
    }

    /// The faulted boot tenure's evidence, read without a store request.
    fn faulted_duty(&self, live: &Live<'_>) -> Option<FaultedDuty> {
        let (tenure, held_at, acknowledged_at) = self.faulted?;
        let at = hosts::DUTY_CELL;
        let shard = self.cells[at].placement.shard;
        let serving = (live[at].as_ref()).filter(|serving| serving.tenure == tenure);
        let withdrawal = match serving {
            Some(serving) => withdrawn(serving.owner.authority_report()),
            None => self.faulted_withdrawal,
        };
        let timed_out =
            (self.duty_unknowns.borrow().iter()).find_map(|&(key, changed)| match key {
                Key::Shard(of) if of == shard && changed => Some(hosts::DutyWrite::Reserve),
                Key::Shard(of) if of == shard => Some(hosts::DutyWrite::Confirm),
                Key::Page(of, _) if of == shard => Some(hosts::DutyWrite::Page),
                _ => None,
            });
        let counts = self.duty_counts.borrow();
        let writes = |of: &dyn Fn(&Key) -> bool| -> u64 {
            counts
                .iter()
                .filter(|(key, _)| of(key))
                .map(|(_, (_, writes))| writes)
                .sum()
        };
        Some(FaultedDuty {
            tenure,
            taken: self.faults.store.borrow().queued(duty_actor(at)) == 0,
            timed_out,
            stale_served: self.stale_read.served(),
            record_writes: writes(&|key| *key == Key::Shard(shard)),
            page_writes: writes(&|key| matches!(key, Key::Page(of, _) if *of == shard)),
            held_at,
            acknowledged_at,
            recoveries: self.cells[at].recoveries.len(),
            withdrawal,
        })
    }

    /// The untouched-shard controls: once an episode's window is open, a store of the duties of the shard at the
    /// plant's index reads its shard record once (`ExtraRead`) or rewrites it at its version (`DutyRewrite`), while
    /// its tenure serves and its duties run.
    fn plant_views(&mut self, live: &Live<'_>) {
        let Profile::Hostile(plant @ (Plant::ExtraRead | Plant::DutyRewrite), at) =
            self.config.profile
        else {
            return;
        };
        let at = at as usize;
        let Some(cell) = self.cells.get(at) else {
            return;
        };
        let serving = live.get(at).and_then(Option::as_ref);
        let running =
            serving.is_some_and(|serving| serving.duties.is_some() && serving.duty_exit.is_none());
        if self.planted || !self.window || !running {
            return;
        }
        let key = Key::Shard(cell.placement.shard);
        let mut store = self.duty_store();
        let read = Store::read(&mut store, &key)
            .expect("a shard record read")
            .expect("a stored shard record");
        ShardRecord::decode(&read.value).expect("the planted shard's record");
        if plant == Plant::DutyRewrite {
            let write = Write::Exact {
                expect: read.version,
                value: read.value,
            };
            let _ = Store::write(&mut store, &key, &write);
        }
        self.planted = true;
    }

    /// The serving duties of cell `at`'s `Live` tenure `serving`, held by `holder`: an inline lane over a store client
    /// of the cell's own duty actor ([`duty_actor`]) inside the outage windows of the cell's holder host
    /// ([`HostOut`]), a watermark log of its own, which starts empty, and the tenure's storage; a control plane over
    /// the fleet's [`plane::Listings`], which [`Fleet::publish_listings`] refreshes; the suffix bounds of the World's
    /// own suffix open ([`super::suffix_bounds`]) and [`duty_periods`] over the
    /// cell's bounds. The duties' storage samples one fixed clock reading, so a suffix step certifies no block.
    ///
    /// The duties are built as a deployed owner's are, through `Duties::capturing` and `Duties::rolling` under
    /// [`roll_cap`]. Three choices come ahead of the tenure's source, in this order. A cell of [`Fleet::plain`]
    /// gets the duties with neither builder. A cell of [`Fleet::capturing`] takes [`open_policy`] for every
    /// tenure, in the drawn cycles as well. In a scenario whose duties take planned requests,
    /// [`Fleet::planned_duties`] chooses the policy by whether the zone's wave has started. In every other case
    /// the capture policy follows the tenure's source. A tenure that attached cold, over a record that
    /// named no checkpoint, owes its first publication from its open under any capture policy (`Duties::settle`),
    /// so the record names a checkpoint of that tenure and a later restart or takeover of the shard loads warm; it
    /// takes [`open_policy`], whose time ceiling places its later passes, in each such scenario but the drawn
    /// cycles. In [`Scenario::Cycles`] such a cold tenure takes [`standing_policy`], so its first pass is due at
    /// its open and no later pass is due by time: the ceiling of [`open_policy`] is the time the run had run at
    /// the open, and a pass it places inside another zone's outage commits the tenure's shard record there,
    /// which the zone check reads as a change of a healthy zone.
    /// Where such a tenure's first pass wrote a unit and its Publish then did not commit, the retry waits for the
    /// ceiling (`Duties::finish`), which no run reaches under the standing policy, so the record would name no
    /// checkpoint of the tenure; the drawn cycles restart no host of a volume loss's zone behind the loss, so no
    /// drawn run loads from that record. A tenure that loaded a named checkpoint takes [`standing_policy`], whose
    /// time ceiling exceeds every run's duration. With the roll cap, a capture start that finds
    /// no free checkpoint slot makes the tenure's roll due (`Duties::bound_refused`): a roll that starts and
    /// runs to its end ends the duties `Rerun(Planned)`, and the process's next incarnation restarts the shard
    /// in place. A tenure that owes a replacement checkpoint, one whose warm load holds every fill past the open
    /// of its suffix log, or one whose record names no checkpoint, with no `Publish` unsettled, when no slot is
    /// left, ends `Rerun(Withdrawn)` at that refusal instead (`Duties::unreplaced`), where the refused start is no
    /// planned one and `closed_to_writes` does not hold of the owner: its authority is neither withdrawn nor
    /// closed, its readiness is `Live`, and it is neither lost nor poisoned. In a scenario whose duties
    /// take planned requests, [`Fleet::planned_duties`] adds the capture policy, the link, the request intake and
    /// the roll cap, and the storage clock follows the round ([`Fleet::advance_clocks`]).
    fn duties_of<'w>(
        &self,
        at: usize,
        serving: &Serving<'w>,
        holder: crate::failover::poll::Holder,
    ) -> FleetDuties<'w> {
        use crate::storage::store::sim::{Faulted, MemLog};
        let store = HostOut {
            holder: (self.config.scenario.hosted()).then(|| self.cells[at].holder as u32),
            faults: self.faults.store.clone(),
            inner: Faulted {
                inner: DutyCounted {
                    stale: self.stale_read.clone(),
                    host: (self.topology.members.get(self.cells[at].holder))
                        .map(|member| member.host),
                    cell: Some(at),
                    ..self.duty_store()
                },
                actor: duty_actor(at),
                faults: self.faults.store.clone(),
            },
        };
        let client = crate::storage::store::Client::open(store, MemLog::default());
        let lane =
            crate::host::Lane::inline(client.expect("a duty's store client"), serving.storage);
        let records = crate::host::duties::Records {
            holder,
            instance: &fleet_instance,
        };
        let periods = duty_periods(&self.cells[at].world.bounds);
        let bounds = super::suffix_bounds();
        self.publish_listings();
        let holder = (self.config.scenario.hosted()).then(|| self.cells[at].holder as u32);
        let unlisted = self.config.planted_at(Plant::Unlisted, at)
            || self.config.planted(Plant::ListingWithheld);
        let plane =
            (!unlisted).then(|| crate::host::lane::Plane(Box::new(self.listings.plane(holder))));
        let mut duties = crate::host::Duties::new(
            (
                &crate::host::HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            lane,
            records,
            plane,
            bounds,
            periods,
        );
        duties.margin_only = true;
        if self.plain.contains(&at) {
            return duties;
        }
        let at_open = self.capturing.contains(&at);
        if self.config.scenario.plans() && !at_open {
            return self.planned_duties(at, serving, duties);
        }
        let now_us = serving.turn * ROUND_US;
        let cold = serving.restores.is_none() && self.config.scenario != Scenario::Cycles;
        let policy = match at_open || cold {
            true => open_policy(now_us),
            false => standing_policy(now_us),
        };
        match duties.capturing(policy, crate::storage::EngineBudget::unlimited()) {
            Ok(duties) => duties.rolling(roll_cap(), 0),
            Err(refused) => panic!("cell {at}'s duties refused the capture policy: {refused:?}"),
        }
    }

    /// Publishes what the serving duties' control plane lists from now on: each zone double's volumes with their
    /// attachment records, or in a fleet with no zone double each cell's volume with its seeded attachments, and the
    /// members inside an outage window of the fault script's current round. The members are the topology's, so the
    /// set agrees with [`HostOut`] for a tenure's holder whether or not the hosts have started.
    fn publish_listings(&self) {
        use crate::failover::attachments::Unlisted;
        let out: BTreeSet<u32> = match self.config.scenario.hosted() {
            true => {
                let faults = self.faults.store.borrow();
                (0..self.topology.members.len() as u32)
                    .filter(|&member| faults.out(member))
                    .collect()
            }
            false => BTreeSet::new(),
        };
        if !self.zones.is_empty() {
            let listed = (self.zones.iter()).flat_map(|double| {
                let failed = double.faults.attachments;
                (double.volumes.iter()).map(move |listed| {
                    let attachments = (!failed).then(|| listed.attachments.clone());
                    (listed.volume, attachments.ok_or(Unlisted))
                })
            });
            self.listings.publish(listed, out);
            return;
        }
        let members = &self.topology.members;
        let seeded = (self.cells.iter()).map(|cell| {
            let attached = cell.attached().into_iter();
            let listed = attached.map(|member| members[member].instance.as_str().to_owned());
            (cell.placement.volume, Ok(listed.collect()))
        });
        self.listings.publish(seeded, out);
    }

    /// `hosts_requests` subtracts reconciler, enrollment, host agent record-view, serving-duty, and local standby-wait
    /// requests from the store's record-request count for cell `at`. A record view is a host agent's read of a shard
    /// record of its zone: at its boot, at its resume, and after a load or a reconciler's step.
    /// `oracles::STANDBY_READS` checks the standby-wait budget.
    fn hosts_requests(&self, at: usize) -> u64 {
        let cell = &self.cells[at];
        let tallied = self.tallied.borrow();
        let reconciled: u64 = cell
            .keys()
            .map(|key| tallied.get(&key).copied().unwrap_or(0))
            .sum();
        let viewed: u64 = {
            let viewed = self.viewed.borrow();
            (cell.keys())
                .map(|key| viewed.get(&key).copied().unwrap_or(0))
                .sum()
        };
        let waited: u64 = cell
            .keys()
            .map(|key| cell.waited.get(&key).copied().unwrap_or(0))
            .sum();
        let duty = self.duty_views(at);
        let deposed = duty.deposed;
        cell.requests(&self.store)
            - reconciled
            - viewed
            - waited
            - duty.volume
            - duty.shard
            - duty.other
            - duty.writes
            - duty.drops
            - deposed.volume
            - deposed.shard
            - deposed.other
            - deposed.writes
    }

    fn standby_client(
        &self,
        member: usize,
        counts: &owners::WaitCounts,
    ) -> crate::storage::store::Client<
        owners::Returning<crate::storage::store::sim::Faulted<DutyCounted>>,
        crate::storage::store::sim::MemLog,
    > {
        let store = crate::storage::store::sim::Faulted {
            // A standby's wait takes no part in a handoff's scripted end or fault: its store holds neither hook.
            inner: DutyCounted {
                counts: counts.keys.clone(),
                hosts: DutyHosts::default(),
                drops: DutyDrops::default(),
                moves: DutyMoves::default(),
                unknowns: DutyUnknowns::default(),
                ends: waves::EndAt::default(),
                fault: handoff_faults::FaultHook::default(),
                ..self.duty_store()
            },
            actor: member as u32,
            faults: self.faults.store.clone(),
        };
        let store = owners::Returning {
            inner: store,
            returned: counts.returned.clone(),
            written: Default::default(),
        };
        let client = crate::storage::store::Client::open(store, self.hosts[member].log.clone());
        client.expect("a host's store client")
    }

    /// A store of the serving duties' counts over the shared store, with no stale read aimed.
    pub(super) fn duty_store(&self) -> DutyCounted {
        DutyCounted {
            inner: self.store.clone(),
            counts: self.duty_counts.clone(),
            hosts: self.duty_hosts.clone(),
            drops: self.duty_drops.clone(),
            moves: self.duty_moves.clone(),
            unknowns: self.duty_unknowns.clone(),
            stale: StaleRead::default(),
            ends: self.waves.ends.clone(),
            fault: self.waves.fault.clone(),
            host: None,
            cell: None,
        }
    }

    /// The serving duties' requests on cell `at`'s records as the untouched-shard check reads them, with zero rounds.
    fn duty_views(&self, at: usize) -> oracles::Views {
        self.duty_views_beside(at, self.holder_host(at))
    }

    fn holder_host(&self, at: usize) -> Option<Host> {
        (self.topology.members.get(self.cells[at].holder)).map(|member| member.host)
    }

    /// `duty_views_beside` computes [`Fleet::duty_views`] with `holder` as the serving host: a request of a duty
    /// store that names another host counts in `deposed`.
    fn duty_views_beside(&self, at: usize, holder: Option<Host>) -> oracles::Views {
        let counts = self.duty_counts.borrow();
        let hosts = self.duty_hosts.borrow();
        let drops = self.duty_drops.borrow();
        let moves = self.duty_moves.borrow();
        let cell = &self.cells[at];
        let mut views = oracles::Views::default();
        for key in cell.keys() {
            let Some(&(reads, writes)) = counts.get(&key) else {
                continue;
            };
            let beside =
                (hosts.iter()).filter(|((host, of), _)| *of == key && Some(*host) != holder);
            let apart = beside.fold(Sent::default(), |sum, (_, sent)| Sent {
                reads: sum.reads + sent.reads,
                writes: sum.writes + sent.writes,
                drops: sum.drops + sent.drops,
            });
            // A volume-record write that is no drop of ended pairs counts with the shard-record and page writes.
            let dropped = drops.get(&key).map_or(0, |drops| drops.0) - apart.drops;
            let deposed = &mut views.deposed;
            let (read, read_apart) = match key {
                Key::Volume(_) => (&mut views.volume, &mut deposed.volume),
                Key::Shard(_) => (&mut views.shard, &mut deposed.shard),
                _ => (&mut views.other, &mut deposed.other),
            };
            *read += reads - apart.reads;
            *read_apart += apart.reads;
            let moved = moves.count_beside(&key, holder);
            views.drops += dropped;
            views.moved += moves.count(&key) - moved;
            views.writes += writes - apart.writes - dropped;
            views.deposed.moved += moved;
            views.deposed.writes += apart.writes;
        }
        views
    }

    /// `deposed_duties` counts the deposed tenures of cell `at` in `live` whose serving duties run.
    fn deposed_duties(&self, live: &Live<'_>, at: usize) -> u64 {
        let slots = self.deposed.iter().zip(live.iter().skip(self.cells.len()));
        let runs = |serving: &Serving<'_>| serving.duties.is_some() && serving.duty_exit.is_none();
        let of_cell =
            slots.filter(|((cell, _), serving)| *cell == at && serving.as_ref().is_some_and(runs));
        of_cell.count() as u64
    }

    /// Cell `at`'s requests, records, duty requests and standby wait periods now, for the untouched-shard check.
    fn sample(&self, live: &Live<'_>, at: usize) -> Sampled {
        Sampled {
            at,
            requests: self.hosts_requests(at),
            seen: self.cells[at].seen(&self.store),
            round: self.round,
            duty: self.duty_views(at),
            holder: self.holder_host(at),
            deposed: self.deposed_duties(live, at),
            waits: self.cells[at].waits.len(),
        }
    }

    /// Records, for each shard that served when the episode's owner crashed, whether its records took a store
    /// request other than its own serving duties' and its standby wait's since the crash, the periods of that wait, what those duties requested, and whether its record's tenure and owner or its route differ from the crash's
    /// sample or its authority no longer reads `Serving`. The samples are taken when the episode's loss closes
    /// (`Fleet::close_losses`): once its GETs drained, and for a crash of standbys alone once the repair has settled.
    ///
    /// The views of a shard whose serving duties a store outage or latency reached during the watch, or that window's
    /// first recovery window, count the rounds and the windows that reached them ([`Fleet::duty_faulted`]), which
    /// lower the floor of their count by those rounds' view periods and one view a window ([`oracles::Views::due`]);
    /// every other rule judges that shard's watch as it judges any other.
    fn watch(&mut self, live: &Live<'_>, episode: &Episode) {
        for neighbor in &episode.before {
            let (faulted, splits) = self.duty_faulted(neighbor.at, neighbor.round);
            let cell = &self.cells[neighbor.at];
            let serves = live[neighbor.at]
                .as_ref()
                .is_some_and(|serving| serving.owner.authority_report().state == State::Serving);
            let (now, then) = (
                self.duty_views_beside(neighbor.at, neighbor.holder),
                neighbor.duty,
            );
            let (apart, before) = (now.deposed, then.deposed);
            let watched = Watched {
                shard: cell.placement.shard,
                requested: self.hosts_requests(neighbor.at) != neighbor.requests,
                moved: cell.seen(&self.store) != neighbor.seen || !serves,
                views: oracles::Views {
                    volume: now.volume - then.volume,
                    shard: now.shard - then.shard,
                    other: now.other - then.other,
                    writes: now.writes - then.writes,
                    drops: now.drops - then.drops,
                    moved: now.moved - then.moved,
                    rounds: self.round - neighbor.round,
                    faulted,
                    splits,
                    deposed: oracles::DeposedViews {
                        tenures: neighbor.deposed,
                        volume: apart.volume - before.volume,
                        shard: apart.shard - before.shard,
                        other: apart.other - before.other,
                        writes: apart.writes - before.writes,
                        moved: apart.moved - before.moved,
                    },
                },
                waits: (!self.hosts.is_empty())
                    .then(|| oracles::Waits::of(&cell.judged_waits(neighbor.waits))),
            };
            self.watched.push((watched, (neighbor.round, self.round)));
        }
    }

    /// The rounds of the watch from round `from` to now in which a store outage or latency window that reaches cell
    /// `at`'s serving duties' actor, or in a run with hosts a store outage of the duties' holder host
    /// ([`HostOut`]), was in force or in its first recovery window, each round counted once however many such windows
    /// hold it, and the count of such windows. The watch's rounds `from..now` and each window's rounds from its firing
    /// to the end of its first recovery window, or to now while it is open, are half-open spans, and a window counts
    /// when the two share a round. Rounds are the fleet's own.
    pub(super) fn duty_faulted(&self, at: usize, from: u64) -> (u64, u64) {
        let (from, now) = (
            from.saturating_sub(self.host_start),
            self.round - self.host_start,
        );
        let actor = duty_actor(at);
        let holder = (self.config.scenario.hosted()).then(|| self.cells[at].holder as u32);
        let mut spans = Vec::new();
        for window in &self.faults.windows {
            let outage = window.action == faults::Action::Outage;
            let store = outage || matches!(window.action, faults::Action::Latency(_));
            let reached = window.reach.holds(actor)
                || outage && holder.is_some_and(|holder| window.reach.holds(holder));
            let end =
                (window.healed()).map_or(now, |healed| healed.saturating_add(window.recovery()));
            let shared = (from.max(window.fired), now.min(end));
            if reached && store && shared.0 < shared.1 {
                spans.push(shared);
            }
        }
        let windows = spans.len() as u64;
        // In order of their first rounds, each span adds the rounds past those the spans before it reach, so a round
        // two windows share counts once and the sum stays inside the watch.
        spans.sort_unstable();
        let (mut rounds, mut reached) = (0u64, 0u64);
        for (first, end) in spans {
            rounds += end.saturating_sub(first.max(reached));
            reached = reached.max(end);
        }
        (rounds, windows)
    }

    /// The neighbour GETs the untouched check judges, outside an exempt shard: each unserved GET, and each served GET
    /// other than a `Beside` one whose watch still covers its shard. A served `Beside` GET goes to a shard a takeover
    /// restored, and a served GET of a loss that released its shard went out while that shard was untouched; no watch
    /// covers either. A GET of an open loss of the host loop is covered unless that loss released its shard, whatever
    /// another loss's watch of the shard holds; a GET with no loss is covered unless some loss released its shard and
    /// no watch of the shard was kept.
    fn judged_neighbours(&self, watched: &[Watched]) -> Vec<&Settled> {
        let covered = |settled: &Settled| {
            let at = settled.at;
            let shard = self.cells[at].placement.shard;
            match settled.loss {
                Some(loss) => !self.released.contains(&(loss, at)),
                None => {
                    !self.released.iter().any(|&(_, of)| of == at)
                        || watched.iter().any(|watch| watch.shard == shard)
                }
            }
        };
        (self.neighbours.iter())
            .filter(|settled| (!settled.beside && covered(settled)) || !settled.served)
            .filter(|settled| {
                let shard = self.cells[settled.at].placement.shard.get();
                !self.exempt(shard, (settled.round, settled.round))
            })
            .collect()
    }

    /// [`HostLog::exempt`] excuses a shard for the whole run, and a fault of its volume excuses an observation whose
    /// fleet-round interval `rounds` overlaps the fault interval ([`Fleet::faulted_during`]).
    fn exempt(&self, shard: u32, rounds: (u64, u64)) -> bool {
        self.log.exempt.contains(&shard) || self.faulted_during(shard, rounds)
    }

    fn reconcile(&mut self) {
        for zone in 1..=self.config.shape.zones {
            let shards: Vec<_> = (self.cells.iter())
                .filter(|cell| cell.placement.zone.0 == zone)
                .map(|cell| cell.placement.shard)
                .collect();
            for _ in 0..self.config.shape.reconcilers {
                self.reconciled.ticks += 1;
                self.reconciled.unnamed += actors::reconcile(&self.store, &shards);
            }
        }
    }

    fn plant_records(&mut self) {
        let Profile::Hostile(plant, at) = self.config.profile else {
            return;
        };
        if plant == Plant::LossEvidence && self.config.scenario.repairs() {
            return;
        }
        let Some(cell) = self.cells.get(at as usize) else {
            return;
        };
        let key = Key::Shard(cell.placement.shard);
        let item = (self.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
        let record = ShardRecord::decode(&item.value).expect("a stored shard record");
        let planted = match plant {
            Plant::TwinTenure => ShardRecord {
                owner: cell.standby,
                standby: None,
                ..record
            },
            Plant::LossEvidence => ShardRecord {
                generation: crate::net::ownership::ShardGeneration::new(
                    record.generation.get() + 1,
                )
                .expect("a next generation"),
                attempts: 0,
                // The tenure's duties recorded its suffix, which a record of the next generation holds none of.
                ancestry: crate::failover::records::Ancestry::default(),
                ..record
            },
            _ => return,
        };
        let write = Write::Exact {
            expect: item.version,
            value: planted.encode(),
        };
        let outcome = Store::write(&mut self.store.clone(), &key, &write);
        self.planted = matches!(outcome, Outcome::Committed(_));
    }

    /// Judges the run. The caller closed every tenure first.
    ///
    /// # Panics
    ///
    /// When the drop rows of a shard's history are not the shard's recorded drops, in order, by tenure, cut and cause.
    /// A passing verdict does not show it: a refusal row excuses the members that a drop releases, so with no later
    /// activation of the shard the history can pass with a drop row that is missing or one too many.
    fn report(&self, live: &Live<'_>, decisions: u64, tape: Vec<u8>) -> Report {
        self.assert_foreign_roots_stand();
        for cell in &self.cells {
            let (world, shard) = (&cell.world, cell.placement.shard);
            assert!(
                cell.reach == records::Reach::Shared || world.reservation.borrow().log.is_empty(),
                "the single-reach device of shard {shard:?} took a reservation command"
            );
            let rows = world.events.iter().filter_map(|event| match event {
                super::Event::Dropped { tenure, cut, cause } => Some((*tenure, *cut, *cause)),
                _ => None,
            });
            let drops = self.drops.iter().filter(|drop| drop.shard == shard);
            let drops = drops.map(|drop| (drop.tenure, world.cut_of(drop.checkpoint), drop.cause));
            assert!(rows.eq(drops), "the drop rows of shard {shard:?}");
        }
        let histories: Vec<_> = (self.cells.iter())
            .map(|cell| (cell.placement.shard, cell.history(&self.store)))
            .collect();
        let shard_versions: Vec<_> = (self.cells.iter())
            .map(|cell| (cell.placement.shard, cell.history_versions(&self.store)))
            .collect();
        let volume_histories = self.volume_histories();
        let attached = self.attached(&volume_histories);
        let standby_local = self.standby_local();
        let looks: Vec<_> = (self.cells.iter())
            .flat_map(|cell| {
                let shard = cell.placement.shard;
                let looks = cell.looks.iter();
                looks.map(move |&(tenure, volume, version)| (shard, tenure, volume, version))
            })
            .collect();
        let activations: Vec<_> = (self.activations.iter())
            .map(|&(at, tenure, host, ended)| (self.cells[at].placement.shard, tenure, host, ended))
            .collect();
        // The World's history records each capture, the seeded one and each the serving duties published, and
        // no certified suffix. A planned scenario's later recovery that loads the seeded checkpoint restores
        // from the suffix its predecessor's duties certified, so it stays undecided there; its sweep is still
        // judged.
        let judgments = self
            .cells
            .iter()
            .zip(&histories)
            .map(|(cell, (_, history))| {
                match self.config.scenario.plans() && restored_a_suffix(history, &cell.recoveries) {
                    true => (Judged::Undecided, Vec::new()),
                    false => cell.judgment(),
                }
            });
        let (judgments, accounts): (Vec<Judged>, Vec<Vec<Preserved>>) = judgments.unzip();
        let settle: Vec<Settle> = (self.cells.iter().zip(live).zip(&histories))
            .map(|((cell, serving), (_, history))| {
                let record = history.last().expect("a stored shard record");
                Settle {
                    shard: cell.placement.shard,
                    serving: (serving.as_ref())
                        .is_some_and(|serving| serves(cell, serving, record)),
                    standby: cell.reach != records::Reach::Shared || record.standby.is_some(),
                    blockers: usize::from(cell.blocked),
                    withdrawals: cell.withdrawals,
                    rounds: (cell.recoveries.iter())
                        .filter(|recovered| recovered.after_crash)
                        .map(|recovered| recovered.rounds)
                        .collect(),
                }
            })
            .collect();
        let host_use = self.host_use();
        let deposes = matches!(
            self.successive(),
            Some(successive::Cell::Isolated | successive::Cell::StaleView)
        );
        let fences = match self.config.zoned() || deposes {
            true => self.page_fences(),
            false => Vec::new(),
        };
        let mut zones = self.zone_log.clone();
        zones.ended = self.ended_behind_the_return();
        let reclaims = self.reclaims();
        let count = |kind: usize| reclaims.iter().filter(|reclaim| reclaim[kind]).count();
        zones.dropped = count(0);
        zones.detached = count(1);
        zones.reclaimed = (reclaims.iter())
            .filter(|reclaim| reclaim.iter().all(|&done| done))
            .count();
        zones.fence_writes = (zones.restarts.iter())
            .filter_map(|(shard, _, tenure, _)| {
                let (_, pages) = fences.iter().find(|(of, _)| of.get() == *shard)?;
                let commits = oracles::fence_commits(pages, *tenure);
                Some(commits.into_iter().flatten().count())
            })
            .sum();
        let censuses = self.census_versions();
        let settled: Vec<oracles::Settled> = match self.repairs() {
            true => (0..self.cells.len())
                .map(|at| self.settled_at(live, at))
                .collect(),
            false => Vec::new(),
        };
        let watched: Vec<Watched> = (self.watched.iter())
            .filter(|(watch, rounds)| !self.exempt(watch.shard.get(), *rounds))
            .map(|&(watch, _)| watch)
            .collect();
        let judged = self.judged_neighbours(&watched);
        let neighbour_gets: Vec<_> = (judged.iter())
            .map(|settled| (self.cells[settled.at].placement.shard, settled.served))
            .collect();
        let overlapped = (judged.iter())
            .filter(|settled| settled.served && settled.inside)
            .count();
        let served = |at: usize| {
            let rows = self.neighbours.iter();
            rows.filter(|settled| settled.at == at && settled.served)
                .count() as u32
        };
        let mut evidence = Evidence {
            histories,
            shard_versions,
            captures: self.cells.iter().map(Cell::captures).collect(),
            opened: (self.cells.iter().enumerate())
                .filter(|(at, _)| !self.capturing.contains(at) && !self.plain.contains(at))
                .filter(|_| !self.config.scenario.plans())
                .flat_map(|(_, cell)| cell.opened())
                .collect(),
            volume_histories,
            pair_reads: Vec::new(),
            activations,
            looks,
            volumes: self.volumes(),
            censuses,
            census_entries: (1..=self.config.shape.zones)
                .filter_map(|zone| self.census_now(crate::failover::standbys::Zone(zone)))
                .map(|census| census.len())
                .sum(),
            fences,
            admissions: self.admissions.clone(),
            settled,
            attached,
            losses: self.losses(),
            replaced: self.replaced(),
            receipts: (0..self.cells.len())
                .map(|at| self.receipt_now(at))
                .collect(),
            listed: self.listed(),
            requests: self.requests(),
            standby_local,
            slots: (0..self.cells.len())
                .map(|at| {
                    let shard = self.cells[at].placement.shard;
                    let census = self.census_now(self.zone_of(at));
                    (
                        shard,
                        census.and_then(|c| c.slot(shard)).map(|slot| slot.host),
                    )
                })
                .collect(),
            watched,
            neighbour_gets,
            overlapped,
            accounts,
            settle,
            host_use,
            drops: self.drops.clone(),
        };
        // The read log is copied after the last `volume_now` call of the report, the reads above included.
        evidence.pair_reads = self.volume_reads.borrow().clone();
        let recon = {
            let mut recon = self.recon.clone();
            recon.incarnations = self
                .reconcilers
                .iter()
                .map(|actor| actor.incarnation)
                .collect();
            recon
        };
        // F5 reads the firings the whole report bears out, so the report is built first and judged once whole.
        let mut report = Report {
            identity: self.config.identity(),
            config: *self.config,
            verdicts: Verdicts::unjudged(),
            takeovers: (evidence.histories.iter())
                .map(|(_, history)| owner_changes(history))
                .sum(),
            shards: (self.cells.iter().enumerate().zip(&evidence.histories))
                .map(|((at, cell), (_, history))| ShardReport {
                    placement: cell.placement,
                    owner: cell.owner,
                    standby: cell.standby,
                    recoveries: cell.recoveries.clone(),
                    slot_reads: cell.slot_reads.clone(),
                    blockers: cell.blockers.clone(),
                    attempts: history.last().map_or(0, |record| record.attempts),
                    neighbour: Neighbour {
                        offered: cell.requested.len() as u32,
                        served: served(at),
                    },
                    requested: cell.requested.clone(),
                    invalidated: cell.invalidated.clone(),
                    unserved: cell.unserved.clone(),
                    reports: cell.reports,
                    waits: cell.waits.clone(),
                    starts: cell.starts.clone(),
                    wait_exits: cell.wait_exits.clone(),
                    unmodeled_waits: cell.unmodeled_waits.clone(),
                    supervised: cell.supervised.borrow().clone(),
                    judged: judgments[at],
                })
                .collect(),
            crashes: self.crashes,
            rounds: self.round,
            reconciled: self.reconciled,
            // `LostProbersCounted` counts as planted where a reconciler runs the zone loop that reads its control,
            // `AckOnUnknown` from the first unknown reply to a duty coverage write, an agent mutant from the first
            // agent decision its hook changed, `IgnoredShare` from the first charge the armed bypass admitted
            // above its room, and `DroppedFence` where a coverage page's history holds one of its write-backs. The
            // slot move of `Scenario::SlotMoved` counts from its witness and leaves the fleet's flag to the profile's
            // plants, whose one-shot gates read that flag.
            planted: self.planted
                || self.supervision_planted()
                || self.uncommitted.get()
                || self.recon.slot_moved.is_some()
                || (self.config.planted(Plant::DroppedFence) && self.fence_dropped())
                || (self.repairs() && self.config.planted(Plant::LostProbersCounted))
                || (self.config.planted(Plant::AckOnUnknown)
                    && (self.duty_unknowns.borrow().iter())
                        .any(|(key, _)| matches!(key, Key::Page(..))))
                || (self.config.planted(Plant::IgnoredShare)
                    && crate::storage::BYPASSED_SHARE.with(std::cell::Cell::get))
                || AgentPlant::fired(self.config),
            decisions,
            actor_turns: self.actor_turns,
            tape,
            hosts: hosts::HostLog {
                rerun_pending: u32::try_from(self.reruns.len()).unwrap_or(u32::MAX),
                ..self.log.clone()
            },
            evidence,
            recon,
            volumes: volumes::VolumeLog {
                stranded: self.stranded(),
                ..self.volumes.clone()
            },
            zones,
            degraded: degraded::DegradedLog {
                planes: self.planes(),
                windows: self.store_windows(),
                firings: self.faults.firings.clone(),
                census_requests: self.census_requests(),
                end: self.round - self.host_start,
                serving: self.serving_log(),
                restarts: restarting::RestartLog {
                    totals: self.restart_totals(),
                    ..self.degraded.restarts.clone()
                },
                ..self.degraded.clone()
            },
            duties: {
                let counts = self.duty_counts.borrow();
                let (reads, writes) = (counts.values())
                    .fold((0, 0), |(r, w), (reads, writes)| (r + reads, w + writes));
                let exits = (self.cells.iter())
                    .flat_map(|cell| {
                        let shard = cell.placement.shard.get();
                        (cell.duty_exits.iter()).map(move |(tenure, exit, named)| {
                            (shard, *tenure, exit.clone(), *named)
                        })
                    })
                    .collect();
                DutyLog {
                    opened: self.cells.iter().map(|cell| cell.duty_opened).sum(),
                    acknowledged: (self.cells.iter()).filter(|cell| cell.acknowledged).count()
                        as u32,
                    reads,
                    writes,
                    exits,
                    faulted: self.faulted_duty(live),
                    torn: self.torn.clone(),
                    lines: {
                        let lines = (self.cells.iter()).flat_map(|cell| {
                            let shard = cell.placement.shard.get();
                            cell.lines.iter().map(move |tenure| (shard, *tenure))
                        });
                        lines.collect()
                    },
                    listings: self.listings.calls(),
                    plain: (self.cells.iter().enumerate())
                        .filter(|(at, _)| self.plain.contains(at))
                        .map(|(_, cell)| cell.placement.shard.get())
                        .collect(),
                }
            },
            cycles: self.cycles.clone(),
            waves: self.waves.log(),
            alarm_log: self.alarms.clone(),
        };
        report.verdicts = report.judged();
        report
    }

    fn requests(&self) -> Vec<(crate::net::ownership::Shard, Vec<(String, usize)>)> {
        use crate::failover::zone_loop::tests::world::Event;
        (self.cells.iter())
            .map(|cell| {
                let mut counts: Vec<(String, usize)> = Vec::new();
                for zone in &self.zones {
                    for event in zone.log.borrow().iter() {
                        if let Event::Attach(volume, instance) = event
                            && *volume == cell.placement.volume
                        {
                            let instance = instance.as_str();
                            match counts.iter_mut().find(|(of, _)| of == instance) {
                                Some((_, count)) => *count += 1,
                                None => counts.push((instance.to_owned(), 1)),
                            }
                        }
                    }
                }
                (cell.placement.shard, counts)
            })
            .collect()
    }

    fn standby_local(&self) -> Vec<(crate::net::ownership::Shard, bool)> {
        let at = (0..self.cells.len()).filter_map(|at| {
            let standby = self.record_now(at).standby?;
            let member = self.member_of(standby)?;
            let enrolled = self.volume_now(at).enrolled(standby);
            let readable = |(pair, local): (Pair, Stored)| {
                (local.0)
                    .is_ok_and(|record| record.pair() == pair)
                    .then_some(pair)
            };
            let local = self.cells[at].local_of(member).and_then(readable);
            Some((
                self.cells[at].placement.shard,
                enrolled.is_some() && local == enrolled,
            ))
        });
        at.collect()
    }

    fn listed(&self) -> Vec<(crate::net::ownership::Shard, Vec<String>)> {
        (self.cells.iter())
            .map(|cell| {
                let volumes = self.zones.iter().flat_map(|zone| zone.volumes.iter());
                let listing = volumes.filter(|listed| listed.volume == cell.placement.volume);
                let attachments = listing.flat_map(|listed| listed.attachments.iter().cloned());
                (cell.placement.shard, attachments.collect())
            })
            .collect()
    }

    fn attached(
        &self,
        histories: &oracles::VolumeHistories,
    ) -> Vec<(crate::net::ownership::Shard, usize)> {
        (self.cells.iter())
            .map(|cell| {
                let most = oracles::most_attached(histories, cell.placement.volume);
                (cell.placement.shard, most)
            })
            .collect()
    }

    /// Every committed version of each volume record the store holds, by volume, oldest first with its store
    /// version, read without a store request.
    fn volume_histories(&self) -> oracles::VolumeHistories {
        let store = self.store.0.borrow();
        let volumes = (store.keys()).filter_map(|key| match key {
            Key::Volume(volume) => Some(*volume),
            _ => None,
        });
        volumes
            .map(|volume| {
                let versions = store.versions(&Key::Volume(volume)).iter();
                let versions = versions.map(|item| {
                    let record =
                        VolumeRecord::decode(&item.value).expect("a volume record that decodes");
                    assert_eq!(record.volume, volume, "a volume record under its key");
                    (item.version.get(), record)
                });
                (volume, versions.collect())
            })
            .collect()
    }

    /// Each member's roles in the shard records and censuses the store holds now: the shards whose record names the
    /// member owner or standby, and the census slots of the member for shards whose record names it in no role. A
    /// shard counts once for a member its record names and its census slot also names, and an attach a pending
    /// replacement plans for the member counts nothing, so this count reads shard roles and can stay below the
    /// zone planner's charge of the member.
    fn roles_now(&self) -> Vec<u32> {
        let store = self.store.0.borrow();
        let records: Vec<ShardRecord> = (self.cells.iter())
            .filter_map(|cell| store.current(&Key::Shard(cell.placement.shard)))
            .map(|item| ShardRecord::decode(&item.value).expect("a stored shard record"))
            .collect();
        let censuses: Vec<crate::failover::standbys::Census> = (1..=self.config.shape.zones)
            .filter_map(|zone| store.current(&Key::Standbys(crate::failover::standbys::Zone(zone))))
            .map(|item| {
                crate::failover::standbys::Census::decode(&item.value).expect("a stored census")
            })
            .collect();
        let slots: Vec<(&ShardRecord, Host)> = (censuses.iter())
            .flat_map(|census| {
                let slot = |record: &ShardRecord| census.slot(record.shard).map(|slot| slot.host);
                records
                    .iter()
                    .filter_map(move |record| Some((record, slot(record)?)))
            })
            .collect();
        (self.topology.members.iter())
            .map(|of| {
                let host = of.host;
                let named =
                    |record: &ShardRecord| record.owner == host || record.standby == Some(host);
                let roles = records.iter().filter(|record| named(record)).count();
                let slots = (slots.iter())
                    .filter(|(record, slot)| !named(record) && *slot == host)
                    .count();
                (roles + slots) as u32
            })
            .collect()
    }

    /// Keeps each member's largest role count over the samples of a reconciler scenario: the seeded records at the
    /// first round and the records and censuses at the end of every round after it, so a count that rises and falls
    /// within one round goes unsampled.
    fn sample_roles(&mut self) {
        let now = self.roles_now();
        self.peak_roles.resize(now.len(), 0);
        for (peak, roles) in self.peak_roles.iter_mut().zip(now) {
            *peak = (*peak).max(roles);
        }
    }

    /// Each host's roles (in a reconciler scenario the round-sampled peak, the largest count the role samples read),
    /// the shares of the loads
    /// it ran, and the sum over its shards of each shard's largest load on it, a load counting the larger of its
    /// storage's peak window and its device double's read bytes and a load that did not open included. Loads of one
    /// shard never run together, so one shard adds one load. The loads of different shards may lie in different
    /// windows, so the sum is an upper bound of the host's window. A scenario with no reconciler takes the roles from
    /// the topology and decodes no stored record for them.
    fn host_use(&self) -> Vec<HostUse> {
        let repairs = self.config.scenario.repairs();
        let now = if repairs {
            self.roles_now()
        } else {
            Vec::new()
        };
        (self.topology.members.iter().enumerate())
            .map(|(member, of)| {
                let loads = |cell: &Cell| {
                    let on = cell.charges.iter().filter(|charge| charge.host == of.host);
                    on.map(|charge| charge.load).max()
                };
                let passes = |cell: &Cell| {
                    let on = cell.charges.iter().filter(|charge| charge.host == of.host);
                    on.map(|charge| charge.pass).max()
                };
                HostUse {
                    host: of.host,
                    roles: match repairs {
                        true => (self.peak_roles.get(member).copied())
                            .unwrap_or(0)
                            .max(now[member]),
                        false => self.topology.roles(member),
                    },
                    shares: (self.cells.iter())
                        .flat_map(|cell| cell.charges.iter())
                        .filter(|charge| charge.host == of.host)
                        .map(|charge| charge.share)
                        .collect(),
                    peak_bytes: self.cells.iter().filter_map(loads).sum(),
                    pass_bytes: self.cells.iter().filter_map(passes).sum(),
                }
            })
            .collect()
    }
}

/// Whether `serving` holds `cell`'s shard at `record`'s `(g, E)` with its serving duties at no exit, its authority
/// `Serving` inside its Report window, its owner `Live`, its client session active and the client's route bound to
/// that tenure.
fn serves(cell: &Cell, serving: &Serving<'_>, record: &ShardRecord) -> bool {
    let named = Tenure {
        g: record.generation.get(),
        a: u64::from(record.attempts) * 2,
    };
    let route = cell.world.routes.route(cell.placement.shard);
    serving.tenure == named
        && serving.duty_exit.is_none()
        && serving.owner.authority_state() == State::Serving
        && in_window(serving)
        && serving.owner.readiness() == Readiness::Live
        && serving.client.state() == SessionState::Active
        && matches!(route, Some(HighWater::Bound(_)))
        && cell.world.high_water() == Some(named)
}

fn in_window(serving: &Serving<'_>) -> bool {
    let authority = serving.owner.authority_report();
    match authority.basis {
        Some(crate::storage::Basis::Record) => authority.refusal.is_none(),
        _ => authority.report_age_us.is_some_and(|age| age < WINDOW),
    }
}

fn owner_changes(history: &[ShardRecord]) -> u32 {
    let moved = (history.windows(2)).filter(|pair| pair[0].owner != pair[1].owner);
    moved.count() as u32
}

/// Waits for the tenure's serving duties to open its suffix, which an invalidation requires, then invalidates object
/// `n` in RAM. Returns whether the invalidation removed an entry.
fn drop_from_ram(serving: &mut Serving<'_>, n: u8, turn: Turn<'_>) -> bool {
    duties_opened(serving, turn) && serving.drop_entry(n)
}

/// The rounds [`duties_opened`] steps a tenure for its duties' open.
const OPEN_ROUNDS: u32 = 64;

/// The renewal window includes the resume round and the next two rounds that the host runs.
const RENEW_ROUNDS: u64 = 2;

/// Steps `serving` with its serving duties, at most [`OPEN_ROUNDS`] rounds, until the duties' tenure open ends, and
/// returns whether it ended `Opened`, read after the last step as well: the duties viewed the records, confirmed the
/// shard record by an exact-version write and, when the record names a checkpoint, reserved the tenure's suffix. A
/// tenure with no duties, or whose duties named an exit, opens nothing.
fn duties_opened(serving: &mut Serving<'_>, turn: Turn<'_>) -> bool {
    use crate::host::duties::Open;
    for _ in 0..OPEN_ROUNDS {
        let Some(duties) = serving
            .duties
            .as_ref()
            .filter(|_| serving.duty_exit.is_none())
        else {
            return false;
        };
        match duties.open() {
            Open::Opened => return true,
            Open::Stopped => return false,
            Open::Due | Open::Viewing | Open::Confirming | Open::Opening => {}
        }
        if turn(serving).is_some() {
            return false;
        }
    }
    let opened = serving.duties.as_ref().map(|duties| duties.open());
    serving.duty_exit.is_none() && opened == Some(Open::Opened)
}

/// A local fill of object `n` on `serving`, stepped with its serving duties: one duty turn follows each owner poll
/// between the fill's writes, as in a fleet round. Returns whether the fill published.
fn filled(world: &mut World, serving: &mut Serving<'_>, n: u8, turn: CellTurn<'_>) -> bool {
    let version = crate::storage::CacheVersion(0);
    serving.fill_stepped(world, n, version, |serving, world| {
        let _ = turn(world, serving);
    })
}

type Turn<'t> = &'t mut dyn FnMut(&mut Serving<'_>) -> Option<crate::host::Exit>;

type CellTurn<'t> = &'t mut dyn FnMut(&mut World, &mut Serving<'_>) -> Option<crate::host::Exit>;

fn read_flights(flights: &mut [Flight], at: usize, world: &mut World, serving: &mut Serving<'_>) {
    let tenure = serving.tenure;
    let own = |flight: &&mut Flight| flight.at == at && flight.get.tenure == tenure;
    for flight in flights.iter_mut().filter(own) {
        serving.observe(world, &mut flight.get);
    }
}

fn cell_turn(
    flights: &mut [Flight],
    at: usize,
) -> impl FnMut(&mut World, &mut Serving<'_>) -> Option<crate::host::Exit> {
    move |world, serving| {
        read_flights(flights, at, world, serving);
        let exit = actors::duties(serving);
        read_flights(flights, at, world, serving);
        exit
    }
}

/// The withdrawal cause an authority report names, or `None` when the authority reads `Serving`.
fn withdrawn(
    authority: crate::storage::AuthorityReport,
) -> Option<crate::failover::serving::Cause> {
    (authority.state != State::Serving)
        .then_some(authority.withdrawal)
        .flatten()
}

/// Records in `world` a checkpoint `serving`'s serving duties published ([`World::note_capture`]), for duties under a
/// capture policy; a tenure of a cell of [`Fleet::plain`] publishes none. `Fleet::turn` and [`duties_acknowledged`] call it after each
/// duty turn they take, a turn that names an exit included, and `Fleet::acknowledge` once before it returns, for the
/// turns of its open, of its FILL and of a faulted tenure's ended duties. A Publish that a planted miss's open
/// ([`drop_from_ram`]) or the stale-view cell's answered Report commits is recorded by the tenure's next observed
/// turn.
fn note_capture(world: &mut World, serving: &Serving<'_>) {
    let capturing =
        (serving.duties.as_ref()).is_some_and(|duties| duties.captures().refused.is_some());
    if capturing {
        world.note_capture(serving);
    }
}

/// The fleet's capture policy with a time ceiling of `ceiling_ns` counted from `start_ns`. No byte trigger fires.
fn capture_policy(ceiling_ns: u64, start_ns: u64) -> crate::storage::CapturePolicy {
    let config = crate::storage::CaptureConfig {
        n_max: 1 << 12,
        slot_bound: 1 << 12,
        byte_trigger: u64::MAX,
        time_ceiling_ns: ceiling_ns,
        paced_unit_ns: 1_000,
        fast_unit_ns: 1_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: 1 << 12,
        extent_words: 1 << 12,
    };
    let mut budget = crate::storage::EngineBudget::unlimited();
    (crate::storage::CapturePolicy::new(config, start_ns, &mut budget))
        .expect("the fleet's capture policy")
}

/// The capture policy of a tenure that opens at `now_us`: a time ceiling of `now_us` from a start of zero, due at
/// the open, which places the first pass of a tenure that loaded a named checkpoint, and due again once the tenure
/// has served as long as the run had run when it opened. A cold tenure's first pass is due at its open whatever the
/// ceiling (`Duties::settle`), and the ceiling places its later passes. A cold tenure of the drawn cycles in a
/// cell of neither [`Fleet::plain`] nor [`Fleet::capturing`] takes [`standing_policy`] in its place
/// ([`Fleet::duties_of`]). The volume's layout holds three checkpoint slots. A capture start that is refused for
/// no free slot (`PossiblyNamed::free_slot`) makes the tenure's roll due. A plain run of [`Scenario::LostAlone`]
/// ends on the replacement's first tenure; the case
/// `a_replacement_s_first_tenure_rolls_at_its_fourth_capture_start_and_restarts_warm` brings that tenure to the
/// refusal at its fourth start under three controls of its own: it owes a publication at each due ceiling, fails
/// one metadata write of the fresh tenure and holds the scenario's script open until the roll.
fn open_policy(now_us: u64) -> crate::storage::CapturePolicy {
    capture_policy(now_us.saturating_mul(1_000).max(1), 0)
}

/// The time ceiling of [`standing_policy`]: longer than any run.
const STANDING_CEILING_NS: u64 = 1 << 50;

/// The capture policy of a tenure that opens at `now_us` over a checkpoint its load restored: a time ceiling of
/// [`STANDING_CEILING_NS`] from its open, which exceeds every run's duration. A cold tenure of the drawn cycles
/// in a cell of neither [`Fleet::plain`] nor [`Fleet::capturing`] takes it as well ([`Fleet::duties_of`]): its
/// open makes its first pass due, and no later pass is due by time.
fn standing_policy(now_us: u64) -> crate::storage::CapturePolicy {
    capture_policy(STANDING_CEILING_NS, now_us.saturating_mul(1_000))
}

/// The cap of a roll at a tenure's bound, and of each planned exit a tenure's duties take: 400 rounds.
fn roll_cap() -> crate::failover::planned::Deadline {
    crate::failover::planned::Deadline::new(u64::from(waves::DEADLINE_US))
        .expect("a nonzero deadline")
}

/// Whether `serving`'s turn named an exit whose tenure the fleet tears down as `serve` does: a rerun, `Deposed`, or
/// `Retire`, whose process then parks. `serve::ended` and `Duties::turn` name `Stopped`, `Deposed`, `Retire` or `Rerun`; a
/// `Held` exit comes from a bring-up or a recovery, before the tenure serves.
fn awaits_teardown(serving: &Serving<'_>) -> bool {
    use crate::host::Exit;
    matches!(
        serving.duty_exit,
        Some(Exit::Rerun(_) | Exit::Deposed | Exit::Retire(_))
    )
}

/// Steps `serving` with its serving duties, at most [`OPEN_ROUNDS`] rounds, until an exit ends them.
fn duties_ended(serving: &mut Serving<'_>, turn: Turn<'_>) {
    for _ in 0..OPEN_ROUNDS {
        if serving.duty_exit.is_some() || serving.duties.is_none() {
            return;
        }
        let _ = turn(serving);
    }
}

/// Steps `serving` with its serving duties, at most [`OPEN_ROUNDS`] rounds, until a turn's duties acknowledge the
/// held INVALIDATE of object `n`: its coverage write's acknowledged commit, which the duties adopted (ACK-ON-COMMIT).
/// Records the INVALIDATE event in `world` and returns true then. A tenure whose duties had named an exit before
/// the call takes no turn and acknowledges nothing; the acknowledgments of a turn that ran are read ahead of that
/// turn's exit, so a turn that acknowledges the held key and names an exit reads as acknowledged. `turn` runs
/// each round: `actors::duties`, or `actors::duties_between_reports` for turns at the owner's
/// last round's time. The World's capture observation ([`note_capture`]) follows each round, the round that ends at
/// an exit included, so a Publish the tenure committed is recorded before the call returns.
fn duties_acknowledged(
    world: &mut World,
    serving: &mut Serving<'_>,
    n: u8,
    turn: CellTurn<'_>,
) -> bool {
    duties_acknowledged_each(world, serving, &[n], turn) == [n]
}

/// [`duties_acknowledged`] for the held INVALIDATEs of the objects `held`, at most [`OPEN_ROUNDS`] rounds an object:
/// the rounds end once every object is acknowledged. Each round records the INVALIDATE event of every object its
/// turn's adopted commit acknowledged, since the duties' next turn replaces that list. Returns the acknowledged
/// objects in the order their events were recorded. With no object held, no round runs.
fn duties_acknowledged_each(
    world: &mut World,
    serving: &mut Serving<'_>,
    held: &[u8],
    turn: CellTurn<'_>,
) -> Vec<u8> {
    let mut pending = held.to_vec();
    let mut acknowledged = Vec::new();
    for _ in 0..OPEN_ROUNDS as usize * held.len() {
        if pending.is_empty() {
            break;
        }
        // A tenure that had exited takes no turn, and its last turn's list is no acknowledgment of this offer.
        let ran = serving.duty_exit.is_none();
        let exited = !ran || turn(world, serving).is_some();
        note_capture(world, serving);
        if !ran {
            break;
        }
        let Some(duties) = serving.duties.as_ref() else {
            break;
        };
        // The turn that ran is read ahead of the break on its exit: a turn may adopt the commit and name an exit.
        let adopted = duties.acknowledged();
        let committed = |n: &u8| {
            let key = crate::storage::warm_sim::object_key(*n);
            adopted.iter().any(|(of, _)| *of == key)
        };
        let (now, later): (Vec<u8>, Vec<u8>) = pending.into_iter().partition(committed);
        pending = later;
        for n in now {
            let tenure = Some(serving.tenure);
            world.events.push(super::Event::Invalidate { n, tenure });
            acknowledged.push(n);
        }
        if exited {
            break;
        }
    }
    acknowledged
}

/// The reads and the writes of the tenures' serving duties, or of one view period of a standby wait, by key.
pub(crate) type DutyCounts =
    std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<Key, (u64, u64)>>>;

/// `DutyHosts` counts duty-store reads, writes and drops of ended pairs by key and by the host the store names.
/// `Sent::writes` includes the drops.
pub(crate) type DutyHosts =
    std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<(Host, Key), Sent>>>;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Sent {
    reads: u64,
    writes: u64,
    drops: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Moves {
    held: std::collections::BTreeMap<(Option<Host>, Key), (crate::storage::store::Version, u64)>,
    batch: bool,
    pending: Option<(Option<Host>, Key)>,
}

impl Moves {
    pub(crate) fn count(&self, key: &Key) -> u64 {
        let of_key = self.held.iter().filter(|((_, of), _)| of == key);
        of_key.map(|(_, held)| held.1).sum()
    }

    /// `count_beside` returns the portion of the key's move count attributed to hosts other than `holder`.
    fn count_beside(&self, key: &Key, holder: Option<Host>) -> u64 {
        let beside = |host: &Option<Host>| host.is_some() && *host != holder;
        let of_key = (self.held.iter()).filter(|((host, of), _)| of == key && beside(host));
        of_key.map(|(_, held)| held.1).sum()
    }

    fn raise(
        &mut self,
        key: &(Option<Host>, Key),
        version: crate::storage::store::Version,
    ) -> bool {
        let above = (self.held.get(key)).is_none_or(|held| version > held.0);
        let held = self.held.entry(*key).or_insert((version, 0));
        held.0 = held.0.max(version);
        above
    }
}

pub(crate) type DutyMoves = std::rc::Rc<std::cell::RefCell<Moves>>;

/// The serving duties' volume-record writes that are drops of ended pairs ([`drops_ended_pairs`]), by key: their
/// count, and each recorded pair the committed ones removed, in commit order.
pub(crate) type DutyDrops =
    std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<Key, (u64, Vec<RecordedPair>)>>>;

/// Whether `written` is an owner's drop of ended pairs from the volume record `read`: both decode, and `written` is
/// `read` with one recorded pair or more removed, each pinning an `Ended` entry of `read`, and nothing else changed,
/// as `VolumeRecord::dropped` builds it.
fn drops_ended_pairs(read: &[u8], written: &[u8]) -> bool {
    let (Ok(read), Ok(written)) = (VolumeRecord::decode(read), VolumeRecord::decode(written))
    else {
        return false;
    };
    let kept =
        |recorded: &&crate::failover::records::RecordedPair| written.pairs.contains(recorded);
    let removed = read.pairs.len() - read.pairs.iter().filter(kept).count();
    let ended = (read.ended_pairs()).filter(|recorded| !written.pairs.contains(recorded));
    let rest = VolumeRecord {
        pairs: read.pairs.iter().filter(kept).copied().collect(),
        ..read.clone()
    };
    removed > 0 && ended.count() == removed && rest == written
}

/// Each recorded pair of the volume record `read` that the volume record `written` lacks, in `read`'s order; none
/// when either fails to decode.
fn removed_pairs(read: &[u8], written: &[u8]) -> Vec<RecordedPair> {
    let (Ok(read), Ok(written)) = (VolumeRecord::decode(read), VolumeRecord::decode(written))
    else {
        return Vec::new();
    };
    let removed = (read.pairs.iter()).filter(|recorded| !written.pairs.contains(recorded));
    removed.copied().collect()
}

/// Each serving-duty write whose reply was unknown, by key, with whether its value differs from the value at the
/// version it conditioned on: a Confirm writes the viewed value back, and a suffix reservation changes it.
pub(crate) type DutyUnknowns = std::rc::Rc<std::cell::RefCell<Vec<(Key, bool)>>>;

/// The stale read a [`DutyCounted`] store serves: the shard and the record kind of the next read it answers as
/// [`Stale`] names, an earlier version or the current one under another namespace, and whether it served one since
/// the fleet started.
#[derive(Debug, Clone, Default)]
pub(crate) struct StaleRead {
    aimed: std::rc::Rc<std::cell::Cell<Option<(crate::net::ownership::Shard, Stale)>>>,
    served: std::rc::Rc<std::cell::Cell<bool>>,
}

impl StaleRead {
    /// Aims the next read of `stale`'s record kind of `shard` that returns a value: for an earlier version, one that
    /// finds two committed versions or more; for [`Stale::Namespace`], one that finds the record.
    pub(crate) fn aim(&self, shard: crate::net::ownership::Shard, stale: Stale) {
        self.aimed.set(Some((shard, stale)));
    }

    /// Whether a read returned the record an aim named.
    pub(crate) fn served(&self) -> bool {
        self.served.get()
    }
}

/// The record, and the form of it, that an aimed stale read returns: in a [`DutyCounted`] store's read and in the
/// reconciler loop's crash boundary (`reconcile::Crashing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stale {
    /// A coverage page of the shard: its first version, whose fence lies below every tenure that fenced it.
    Page,
    /// The shard record: the version before its last, below the mark a client that read the last one holds.
    Record,
    /// The shard record's current version re-encoded under [`OTHER_NAMESPACE`], as another store instance holds it.
    Namespace,
}

/// The store instance [`Stale::Namespace`] reads a shard record from.
pub(crate) const OTHER_NAMESPACE: crate::failover::records::Namespace =
    crate::failover::records::Namespace::new([0x0E; 16]).expect("a nonzero namespace");

/// Counts each read and each write it forwards in `counts`, by key: the store of a tenure's serving duties and of a
/// standby wait's view period, which aims no stale read. Each exact write of a volume record that drops ended pairs
/// from the committed version its condition names ([`drops_ended_pairs`]) also counts in `drops`, whether it commits
/// or loses that version to a later write, and one the store commits inside the write's own call adds each pair it
/// removed, whatever the reply: the key's versions grew and the last holds the write's bytes. A drop the store holds
/// commits inside a later request and adds its pairs only where that request is a write of the same bytes through
/// this store. Each
/// write whose reply is unknown joins `unknowns`. While `stale` aims at a shard and a record kind, the next read of
/// such a record of the shard that returns a value returns the record as [`Stale`] names it, clears the aim and marks
/// the stale read served: an earlier version once two committed versions or more stand, or the current version under
/// [`OTHER_NAMESPACE`]. An unavailable reply returns as the store gave it and keeps the aim.
pub(crate) struct DutyCounted {
    pub(crate) inner: Shared,
    pub(crate) counts: DutyCounts,
    pub(crate) hosts: DutyHosts,
    pub(crate) drops: DutyDrops,
    pub(crate) moves: DutyMoves,
    pub(crate) unknowns: DutyUnknowns,
    pub(crate) stale: StaleRead,
    /// The transfer whose target's attach this store ends just before the transfer write, in the planned handoff's
    /// ended form.
    pub(crate) ends: waves::EndAt,
    /// The handoff fault cell's hook, and the host and the cell of the tenure whose duties this store serves.
    pub(crate) fault: handoff_faults::FaultHook,
    pub(crate) host: Option<Host>,
    pub(crate) cell: Option<usize>,
}

impl Store for DutyCounted {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, crate::storage::store::Unavailable> {
        if handoff_faults::dead(&self.fault, self.cell) {
            return Err(crate::storage::store::Unavailable);
        }
        self.counts.borrow_mut().entry(*key).or_default().0 += 1;
        if let Some(host) = self.host {
            self.hosts
                .borrow_mut()
                .entry((host, *key))
                .or_default()
                .reads += 1;
        }
        // An unavailable reply stands, and the aim waits for a read that returns a value.
        let read = Ok(self.inner.read(key)?);
        if let (Key::Volume(_), Ok(Some(item))) = (key, &read) {
            let mut moves = self.moves.borrow_mut();
            if moves.raise(&(self.host, *key), item.version) && moves.batch {
                moves.pending = Some((self.host, *key));
            }
        }
        let aimed = match (key, self.stale.aimed.get()) {
            (Key::Page(shard, _), Some((of, Stale::Page))) => (*shard == of).then_some(Stale::Page),
            (Key::Shard(shard), Some((of, Stale::Record))) => {
                (*shard == of).then_some(Stale::Record)
            }
            (Key::Shard(shard), Some((of, Stale::Namespace))) => {
                (*shard == of).then_some(Stale::Namespace)
            }
            _ => None,
        };
        let Some(aimed) = aimed else {
            return read;
        };
        let store = self.inner.0.borrow();
        let versions = store.versions(key);
        if aimed == Stale::Namespace {
            let Some(mut current) = versions.last().cloned() else {
                return read;
            };
            let record = ShardRecord::decode(&current.value).expect("a stored shard record");
            let other = ShardRecord {
                namespace: OTHER_NAMESPACE,
                ..record
            };
            current.value = other.encode();
            self.stale.aimed.set(None);
            self.stale.served.set(true);
            self.moves.borrow_mut().pending = None;
            return Ok(Some(current));
        }
        let at = match aimed {
            Stale::Page => 0,
            Stale::Record => versions.len().saturating_sub(2),
            Stale::Namespace => unreachable!("served above"),
        };
        let Some(earlier) = versions.get(at).filter(|_| versions.len() >= 2).cloned() else {
            return read;
        };
        self.stale.aimed.set(None);
        self.stale.served.set(true);
        self.moves.borrow_mut().pending = None;
        Ok(Some(earlier))
    }

    fn read_all(
        &mut self,
        keys: &[Key],
    ) -> Vec<Result<Option<Item>, crate::storage::store::Unavailable>> {
        use crate::storage::store::sim::Armed;
        self.batch(true);
        let reads = keys.iter().map(|key| self.read(key)).collect();
        self.batch(false);
        reads
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.counts.borrow_mut().entry(*key).or_default().1 += 1;
        if let Some(host) = self.host {
            self.hosts
                .borrow_mut()
                .entry((host, *key))
                .or_default()
                .writes += 1;
        }
        let conditioned = match write {
            Write::Create(_) => None,
            Write::Exact { expect, .. } => {
                let store = self.inner.0.borrow();
                let versions = store.versions(key);
                (versions.iter().find(|item| item.version == *expect))
                    .map(|item| item.value.clone())
            }
        };
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        let read = (conditioned.as_deref()).filter(|_| matches!(key, Key::Volume(_)));
        let drop = read.filter(|read| drops_ended_pairs(read, value));
        if drop.is_some() {
            self.drops.borrow_mut().entry(*key).or_default().0 += 1;
            if let Some(host) = self.host {
                self.hosts
                    .borrow_mut()
                    .entry((host, *key))
                    .or_default()
                    .drops += 1;
            }
        }
        waves::end_before_transfer(&self.ends, &self.inner, key, write);
        if handoff_faults::dead(&self.fault, self.cell) {
            return Outcome::Unknown;
        }
        let before = (
            self.fault.borrow().met.len(),
            self.inner.0.borrow().versions(key).len(),
        );
        let outcome = match handoff_faults::meet(&self.fault, self.host, &self.inner, key, write) {
            handoff_faults::Act::Pass => self.inner.write(key, write),
            handoff_faults::Act::CommitUnknown => {
                let _ = self.inner.write(key, write);
                Outcome::Unknown
            }
            handoff_faults::Act::Answer(outcome) => outcome,
        };
        handoff_faults::answered(&self.fault, before, &self.inner, key, outcome);
        if let (Key::Volume(_), Outcome::Committed(version)) = (key, outcome) {
            self.moves.borrow_mut().raise(&(self.host, *key), version);
        }
        if let Some(read) = drop {
            // The store committed this drop inside this call when the key's versions grew and the last holds the
            // drop's bytes. The reply does not say: a commit can come with an unknown reply and a `Committed` reply
            // with no commit, and a held write the store applies ahead of this reply grows the count beside a
            // refusal of this one.
            let store = self.inner.0.borrow();
            let versions = store.versions(key);
            let own = versions.last().is_some_and(|item| item.value == *value);
            if versions.len() > before.1 && own {
                let removed = removed_pairs(read, value);
                (self.drops.borrow_mut().entry(*key).or_default().1).extend(removed);
            }
        }
        if outcome == Outcome::Unknown {
            let changed = conditioned.as_ref() != Some(value);
            self.unknowns.borrow_mut().push((*key, changed));
        }
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

impl crate::storage::store::sim::Armed for DutyCounted {
    fn arm_next(&mut self, arm: crate::storage::store::sim::Arm) -> usize {
        self.inner.arm_next(arm)
    }

    fn disarm(&mut self, before: usize) {
        self.inner.disarm(before);
    }

    fn batch(&mut self, open: bool) {
        let mut moves = self.moves.borrow_mut();
        moves.batch = open;
        if let Some(key) = moves.pending.take().filter(|_| !open)
            && let Some(held) = moves.held.get_mut(&key)
        {
            held.1 += 1;
        }
    }
}

/// The store of a tenure's serving duties inside its holder host's store outages: inside an outage window of
/// `holder`, or of every actor, a read returns no value and a write is unknown, and neither reaches `inner`, so no
/// arm of the duty actor is taken. A run with no hosts gives no holder.
pub(crate) struct HostOut<S> {
    pub(crate) holder: Option<u32>,
    pub(crate) faults: std::rc::Rc<std::cell::RefCell<crate::storage::store::sim::ActorFaults>>,
    pub(crate) inner: S,
}

impl<S> HostOut<S> {
    fn out(&self) -> bool {
        (self.holder).is_some_and(|holder| self.faults.borrow().out(holder))
    }
}

impl<S: Store> Store for HostOut<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, crate::storage::store::Unavailable> {
        match self.out() {
            true => Err(crate::storage::store::Unavailable),
            false => self.inner.read(key),
        }
    }

    fn read_all(
        &mut self,
        keys: &[Key],
    ) -> Vec<Result<Option<Item>, crate::storage::store::Unavailable>> {
        match self.out() {
            true => (keys.iter())
                .map(|_| Err(crate::storage::store::Unavailable))
                .collect(),
            false => self.inner.read_all(keys),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match self.out() {
            true => Outcome::Unknown,
            false => self.inner.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The fault actor of cell `at`'s serving duties. Hosts take the actors from 0 and reconcilers the ones after the
/// hosts, so the duties take theirs from `DUTY_ACTORS`, one a cell: an arm queued for it reaches that cell's duties
/// alone, whichever host serves the cell.
pub(crate) fn duty_actor(at: usize) -> u32 {
    DUTY_ACTORS + at as u32
}

pub(crate) const DUTY_ACTORS: u32 = 1 << 16;

/// The record view period of a fleet tenure's duties, in microseconds on the owner's poll timeline: three rounds.
pub(crate) const DUTY_VIEW_US: u64 = 3 * ROUND_US;

/// The duties' listing deadline: an inline lane runs a listing at its submission, and the duties adopt its
/// completion at a later turn, one round later when no other completion is ahead of it and two rounds later when one
/// is.
const DUTY_LISTING_DEADLINE_US: u64 = 2 * ROUND_US;

/// The duties' listing period, five view periods.
const DUTY_LISTING_US: u64 = 5 * DUTY_VIEW_US;

/// The longest span a tenure's duties hold a listing under [`duty_periods`], as `host::duties::Periods::new` bounds
/// it: the listing period, the listing deadline, the longer of the listing and store deadlines, and one store call.
fn duty_listing_hold_us() -> u64 {
    let periods = duty_periods(&reconcile::bounds());
    let (listing, store) = (periods.listing_deadline_us(), periods.store_deadline_us());
    DUTY_LISTING_US + listing + listing.max(store) + store
}

/// The duties' periods over `bounds`: a view every [`DUTY_VIEW_US`], a listing every [`DUTY_LISTING_US`], a store deadline of
/// one microsecond and a listing deadline of [`DUTY_LISTING_DEADLINE_US`], which `Periods::new` admits under the
/// fleet's bounds.
pub(super) fn duty_periods(
    bounds: &crate::failover::bounds::Bounds,
) -> crate::host::duties::Periods {
    let deadlines = (1, DUTY_LISTING_DEADLINE_US);
    let periods =
        crate::host::duties::Periods::new(bounds, DUTY_VIEW_US, DUTY_LISTING_US, deadlines);
    periods.expect("the fleet's duty periods")
}

/// The instance of the fleet host `host`, as `Topology::draw` names every member's.
fn fleet_instance(host: Host) -> Option<crate::failover::attachments::InstanceId> {
    Some(crate::failover::sim::instance_of_host(host))
}

type Pinned = (&'static str, fn(u64) -> Config, u64);

pub(crate) const ROOTS: std::ops::RangeInclusive<u64> = 1..=16;

/// The runs the worker's fleet report case runs, replays and prints a digest of, in its own process and in two fresh
/// ones, on every pull request and push: each pin costs that path four runs with their replays. One restart cell and
/// one takeover cell stand here for the owner-path cells; [`REPLAYED`] holds the other six and the five
/// successive-owner cells.
/// The deploy wave and the planned handoff stand here on root 2: the gate, the deploy phase, the request sink and the
/// duties' planned exit run in no other pinned run.
pub(crate) const PINNED: [Pinned; 10] = [
    ("six", Config::six, 1),
    ("six", Config::six, 2),
    ("dense", Config::dense, 1),
    ("dense", Config::dense, 2),
    ("host-loss", Config::host_loss, 1),
    ("host-loss", Config::host_loss, 2),
    (
        "restart-unknown-lost",
        |root| Config::restart(root, restarting::Cell::Unknown { commit: false }),
        2,
    ),
    (
        "takeover-cas-unknown-lost",
        |root| Config::takeover(root, restarting::Takeover::Unknown { commit: false }),
        2,
    ),
    ("wave", Config::wave, 2),
    ("planned-handoff", Config::planned_handoff, 2),
];

/// The owner-path cells that the scheduled tier's pinned check runs, replays and runs again to one digest in one
/// process, beside the pins of its root ([`pinned_runs`] with a root).
pub(crate) const REPLAYED: [Pinned; 11] = [
    (
        "restart-outage",
        |root| Config::restart(root, restarting::Cell::Outage),
        2,
    ),
    (
        "restart-latency",
        |root| Config::restart(root, restarting::Cell::Latency),
        2,
    ),
    (
        "restart-unknown-committed",
        |root| Config::restart(root, restarting::Cell::Unknown { commit: true }),
        2,
    ),
    (
        "takeover-outage",
        |root| Config::takeover(root, restarting::Takeover::Outage),
        2,
    ),
    (
        "takeover-latency",
        |root| Config::takeover(root, restarting::Takeover::Latency),
        2,
    ),
    (
        "takeover-cas-unknown-committed",
        |root| Config::takeover(root, restarting::Takeover::Unknown { commit: true }),
        2,
    ),
    (
        "isolated-old-owner",
        |root| Config::successive(root, successive::Cell::Isolated),
        2,
    ),
    (
        "old-host-returns",
        |root| Config::successive(root, successive::Cell::Returning),
        2,
    ),
    (
        "successor-stopped-before-preempt",
        |root| Config::successive(root, successive::Cell::Interrupted { preempted: false }),
        2,
    ),
    (
        "successor-stopped-after-preempt",
        |root| Config::successive(root, successive::Cell::Interrupted { preempted: true }),
        2,
    ),
    (
        "third-host-recovery",
        |root| Config::successive(root, successive::Cell::ThirdHost),
        2,
    ),
];

/// A function that runs a configuration: [`run`] itself, or [`run_shared`], which returns a copy of the test
/// process's one run of it.
pub(crate) type Runner = fn(&Config) -> Result<Report, Stopped>;

/// Runs `config` through `first` and replays its recording afresh; returns the report when the run earns credit and
/// its replay is equal.
///
/// # Errors
///
/// The name, the root and the `Stopped` value when the run returns no report, the run's report lines when it earns
/// no credit, and the name, the root and the replay's result when the replay stops or differs from the run.
fn credited_replay(name: &str, config: &Config, first: Runner) -> Result<Report, String> {
    let root = config.root;
    let report = first(config).map_err(|stopped| format!("{name} root {root}: {stopped:?}"))?;
    if !report.credit().passed() {
        return Err(report.lines().join("\n"));
    }
    let replayed = replay(config, &report.recording());
    alike(name, &report, &replayed)?;
    Ok(report)
}

/// The runs of [`pinned_runs`]: with `only` unset every row of [`PINNED`], and with a root the rows of [`PINNED`] and
/// of [`REPLAYED`] on that root, in that order.
pub(crate) fn pins(only: Option<u64>) -> impl Iterator<Item = Pinned> {
    let replayed = REPLAYED.into_iter().filter(move |_| only.is_some());
    let rows = PINNED.into_iter().chain(replayed);
    rows.filter(move |pin| only.is_none_or(|at| at == pin.2))
}

/// Runs each run of [`pins`] through `first` and replays it, and returns one digest line per run. The fast tier runs
/// root 1, the scheduled tier root 2 with the eleven cells of [`REPLAYED`], and the worker every row of [`PINNED`].
///
/// # Errors
///
/// The pin's name and root with the `Stopped` value when a run returns no report, the run's report lines when
/// it earns no credit, and the pin's name and root with the replay's result when the replay stops or differs from
/// the run.
pub(crate) fn pinned_runs(only: Option<u64>, first: Runner) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    for (name, config, root) in pins(only) {
        let report = credited_replay(name, &config(root), first)?;
        lines.push(format!(
            "fleet: pinned {name} root {root}: credit pass; digest {}",
            report.digest()
        ));
    }
    Ok(lines)
}

fn alike(name: &str, report: &Report, replayed: &Result<Report, Stopped>) -> Result<(), String> {
    if replayed.as_ref() == Ok(report) {
        return Ok(());
    }
    let root = report.config.root;
    Err(format!("{name} root {root} replayed to {replayed:?}"))
}

/// The root of the crash table's pinned line.
pub(crate) const CRASH_TABLE_ROOT: u64 = 1;

/// Runs each of `cells` on `root` through `first` and replays it, in order, and returns one digest line over the
/// cells' digests. The
/// worker's pinned lines pass every cell of the crash table.
///
/// # Errors
///
/// As [`pinned_runs`], for the first cell that returns no report, earns no credit, or has a replay that stops or
/// differs from its run.
pub(crate) fn crash_table(
    root: u64,
    cells: &[reconcile::CrashCell],
    first: Runner,
) -> Result<String, String> {
    let mut digests = Sha256::new();
    for &cell in cells {
        let report = credited_replay(&cell.name(), &Config::crash(root, cell), first)?;
        digests.update(report.digest());
    }
    let digest = hex(&digests.finalize());
    Ok(format!(
        "fleet: pinned crash-table root {root}: credit pass; digest {digest}"
    ))
}

/// Runs both shapes on `roots` through `first` and returns each run's summary, then one line with the run count and the slowest
/// recovery after a crash, the recoveries [`SETTLE_ROUNDS`] bounds.
///
/// # Errors
///
/// The root with the `Stopped` value when a run returns no report, and the run's report lines when it earns no
/// credit. Credit refuses an owner change and a recovery past the settle bound.
pub(crate) fn roots(
    roots: std::ops::RangeInclusive<u64>,
    first: Runner,
) -> Result<Vec<String>, String> {
    let shapes = [Config::six, Config::dense].into_iter();
    sweep(shapes.flat_map(|config| roots.clone().map(config)), first)
}

fn sweep(configs: impl Iterator<Item = Config>, first: Runner) -> Result<Vec<String>, String> {
    let (mut lines, mut slowest) = (Vec::new(), 0);
    for config in configs {
        let root = config.root;
        let report = first(&config).map_err(|stopped| format!("root {root}: {stopped:?}"))?;
        let rounds = (report.shards.iter())
            .flat_map(|shard| shard.recoveries.iter())
            .filter(|recovered| recovered.after_crash)
            .map(|recovered| recovered.rounds);
        slowest = slowest.max(rounds.max().unwrap_or(0));
        if !report.credit().passed() {
            return Err(report.lines().join("\n"));
        }
        lines.push(report.summary());
    }
    lines.push(format!(
        "fleet: roots: {} runs passed, 0 takeovers, settle at most {slowest} of {SETTLE_ROUNDS} rounds",
        lines.len()
    ));
    Ok(lines)
}
