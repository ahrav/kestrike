//! The host agent's core: one turn over the host detector [`Watch`] that admits heartbeats, syncs the records,
//! ticks the detector, sends heartbeats once per detector window, exchanges indirect probe messages with other
//! hosts' agents, seals one host report per report period and addresses each revalidated nomination to the local
//! process whose last status shows it standing by for the shard.
//!
//! Invariants:
//!
//! - DETECTION-CARRIES-NO-SAFETY: [`Agent::turn`] takes values and returns values. The agent issues nominations,
//!   and the takeover performs the shard record's compare-and-swap that decides an ownership change.
//! - NAMED-STANDBY: the agent keeps each nomination the detector published until a sync stops listing its target,
//!   and sends a [`Nominate`](Inbound::Nominate) for it at most once per detector window, each time with a fresh
//!   witness from [`Watch::revalidate`] that expires one window after its mint.
//! - SELF-SUSPICION: [`Watch::revalidate`] refuses while the observer suspects itself, so the agent sends a
//!   nomination only outside self-suspicion and returns the tick's repair demand during it.
//! - HOST-HEALTH: the heartbeat's health bit is false only while the last synced record of a shard names this host
//!   as owner and a standby on another host, and the process for the record's active volume reports a hold, remains
//!   silent past the restart grace, or has no status in the agent's table for longer than the restart grace since
//!   the first sync in the role's current run of consecutive mentions.
//!   A status of the role's volume that the table holds from before that run ends the last check, and the hold and
//!   silence rules judge it by its phase and its receipt times. When a status that names another shard replaces a
//!   role's row, the agent measures that role's wait for its next status from the replaced row's silence anchor.
//!   A process holds while its status shows the phase `Held`, or carries the exit label `Held` in a phase other
//!   than `Serving`. A withdrawal label `suspend` in the entry that [`Agent::own_entry`] returns for the status
//!   overrides both conditions, and the next
//!   start's `Starting` status, which carries the exit label `Held`, turns the bit. For refused-start and rerun exit labels, the `Held` phase determines the hold.
//!   A `Parked` or `Closing` row is exempt from silence while its receipt is at most [`STALE_US`] old. A receipt is
//!   the turn that handed the agent a status its process published since the previous turn. During `Parked` status
//!   publication and during `Closing`, the process publishes once per status period. At the end of a view period,
//!   a parked process can take up to about 3.7 s between publications when the role read uses both store requests'
//!   full deadlines and one publish attempt is refused; the restart grace is 60 s. Past the exemption the row's
//!   silence counts from the same clock: a final `Parked` or `Closing` row that renewed the clock stays within
//!   the restart grace through 60 s after its receipt and exceeds it one microsecond later. If `Starting`
//!   remains the latest published status after a park, the same restart grace applies to the `Starting` row.
//!   The bit is host-wide.
//!   Peers read a false bit in the detector's onset count of windows as a declared failure (DECLARED-FRESH in
//!   `failover::detect::host`), which the arbiter nominates on the ordinary quorum while every counted vote reads
//!   silent or declared and the declarations of fewer than [`SELF_SUSPECT`] hosts stand at the standby's detector
//!   (DECLARED-BRAKE), the threshold that also starts its self-suspicion; so a held owner's standby takes it over on
//!   host probes, which all vote in [`PROBER_CLASS`]. A healthy bit with stalled counters reads as a gray failure,
//!   which still needs votes of a second observer class, so host probes alone do not nominate it.
//! - MONOTONE-PROGRESS: the heartbeat's device and request counts are the host's totals since the agent started,
//!   each status adding its increase over the last one of the same incarnation and tenure, so a tenure that
//!   restarts its counts or a status that goes stale lowers neither. The agent keeps that last status's counts per
//!   volume for as long as it runs, so a process whose status row a sync dropped adds only its increase when it
//!   publishes again.
//! - PROBE-OUTSIDE-PARTITION: the agent sends each request of [`Watch::probes`] once, sealed under its probe key with
//!   its boot nonce, to at most [`MAX_PROBERS`] hosts of the last sync's placement outside the suspect's partition
//!   that hold a probe key, one per partition before a second of any, the order within and across partitions
//!   rotating with each request about that suspect and with this host's number. Heartbeats go to every placed host,
//!   which includes every host the records name, so a prober that tracks the suspect hears it. After the turn's tick
//!   the agent answers an authenticated request about a host its detector tracks with the reading
//!   [`Watch::liveness`] gives. While the agent suspects itself or distrusts its clock,
//!   a DEAD reading answers UNKNOWN. It suspects itself from a tick that returns a repair demand until a tick that
//!   returns none, which is a tick at or after the demand's deadline. An ALIVE reading answers UNKNOWN unless
//!   [`Watch::hears`] holds at the turn's time: the newest heartbeat the detector admitted from the suspect reported
//!   it healthy and arrived in its current observation generation, the latest receipt among the healthy heartbeats
//!   admitted since the last unhealthy one is at most `h + jitter` and less than `D·h - tau - jitter` earlier, and
//!   fewer than `D` stalled windows stand. The reading a track or a retrack starts with therefore vetoes nothing at
//!   the observer, and neither does the reading of a prober whose windows trail the observer's: a
//!   silent suspect's last heartbeat, received here at most `jitter` after the observer received it, is at least
//!   `D·h - tau - jitter` old by this host's clock when the observer's first request can be answered. A prober whose
//!   windows trail an observer's declaration, or whose new-peer grace holds the declaration back, answers UNKNOWN
//!   while the suspect's newest heartbeat reports it unhealthy. A suspect that sends healthy heartbeats with stalled
//!   counters reads ALIVE here until `D` stalled windows, so a trailing prober still vetoes a gray suspicion's cycle.
//! - PROBE-REPLY-BOUND: a reply reaches [`Watch::probe`] only after it verifies under its prober's probe key and
//!   matches every field of a request the agent sent to that prober in its current boot and holds no answer to,
//!   with [`PROBER_CLASS`] as its observer class. Each sent request takes one answer per prober and is kept for one
//!   window past the time a DEAD vote on it stops counting, which covers the judging window, so a late ALIVE veto
//!   still reaches the detector, which judges the reply's cycle and round. The turn drops expired bindings before it
//!   reads any reply. After an accepted sync moves a prober or takes it out of the placement, its bindings pass only
//!   an ALIVE reply, so a DEAD or UNKNOWN reading counts only in the partition where the probe was requested.
//!   [`Watch::probe`] takes that ALIVE veto while the last sync places the prober outside the suspect's partition and
//!   refuses it otherwise.
//! - KEYS-WITH-PLACEMENT: an accepted sync sets the records, the placement, the peers' keys and the directory
//!   version together.
//! - REPORT-PER-PERIOD: the agent seals a `SCHEMA` report on its first turn and on the first turn after each `Writer` period elapses.
//!   See `docs/DECISIONS.md` for entry selection and ordering.
//! - HELD-RESTART-LATCH: the final status of a restart that ended held at a named check
//!   ([`held_status`](super::recover::held_status)) latches for its volume, outside the freshness rule, and each
//!   report seals its diagnostic entry while the latch stands, with two exceptions: a last or final status that the
//!   agent kept of the volume for one more report takes the volume's one entry in that report, and the report's
//!   entry cap, `MAX_ENTRIES`, can leave the latch out. The entry seals from the latch alone and credits no
//!   owned role in the producer-missing gauge, since its process has ended. The final status of a bring-up held on
//!   a refused warm load ([`held_load_status`](super::recover::held_load_status)) latches by the same rule, and its
//!   entry, at the tenure its incarnation activated, seals and counts the same way. The latch clears on a later status of the
//!   volume that passes INCARNATION-ORDER and the replay checks, with one exception: a `Starting` status with no
//!   entry that carries the exit label `held` and a later incarnation than the latch's keeps the latch
//!   (STARTING-ORDER in [`super`]). [`Agent::expire`] clears a latch kept this way once the first such status the
//!   agent took since the latch was set is more than the restart grace old. The count starts once: a later
//!   `Starting` status labelled `held` leaves it running, and a final held status that replaces the latch ends it.
//!   A caller that refused a frame of a later incarnation's process for its link
//!   version has no status of that process to give: it gives a notice of the incarnation ([`Inputs::unread`]), which
//!   leaves the latch as such a `Starting` status does. The first notice the agent takes while neither count runs
//!   on the latch starts a count of its own, and no later notice renews it: [`Agent::expire`] clears the latch once
//!   that notice is more than the restart grace old, where the agent took no such `Starting` status in that time.
//!   The first such status starts the count above in the place of the notice's, and no notice renews that count.
//!   The latch also clears on a sync that lists no record of the shard, or lists one at or past the
//!   status's target unless it names this host owner of the volume at the target or one attempt above it; and with
//!   the agent, which keeps it in memory only. It clears as well where the agent's caller states that the volume's
//!   store was erased ([`Agent::erased`]), which drops each status kept of the volume for a later report with the
//!   latch, and takes the volume's row out of the rows: the lab build's supervisor alone says so, where its record
//!   reads emptied. The row's status keeps its entry in the reports while it is fresh (AGENT of the host report's
//!   record), so a final held status, which seals from its latch alone, seals none behind that word. A `Starting` status with no entry is its incarnation's first, so one
//!   that arrives behind a final held status of the same incarnation is that first status delivered again: the
//!   agent drops it, whether a latch of the final status stands or a sync cleared it. The agent judges a final status against its last sync alone, and a
//!   turn applies its sync ahead of its statuses (SYNC-BEFORE-STATUS), so the last sync of a status that arrives in
//!   a turn with an accepted sync is that turn's: a final status handed over with the first sync that lists its
//!   record latches in that turn. A final status that arrives while no record of the last sync supports it
//!   ([`Agent::stands`]) sets no latch, and that sync clears the latch of one that came ahead of it, so the two
//!   leave no latch in either order.
//!   A final status that arrives after a lagging sync of a record older than its target latches, also where
//!   an earlier sync listed the record past the target, and that latch clears on the events above. A sync keeps
//!   the row that holds a latched status for as long as the latch stands, and every other row of a latched volume
//!   stays while a record lists its role or its receipt is at most the restart grace old.
//!   A final status of the volume's newest incarnation latches, or of a later one whose `Starting` status the cell
//!   lost before a take. The status carries no tenure, so it gives no heartbeat entry and no progress credit, and
//!   HOST-HEALTH reads its process held where the final status takes the volume's row; behind the final status of
//!   a refusal that the second slot holds, HOST-HEALTH reads the row that the agent keeps or writes for it, by the
//!   rule below.
//!   One final status is stored in no status row and writes none: that of a bring-up held on a warm load that ended
//!   `collided` or `metadata-failed` ([`VolumeEntry::held_unrefused_load`]). It counts in INCARNATION-ORDER and
//!   latches by the rule above, which replaces or clears its volume's latch. The status of the volume's row stays as
//!   it stood, and the Report metadata that the row kept for the heartbeat goes. The final status ends no unreported
//!   run of its role, and a sync keeps no row for its latch, so HOST-HEALTH reads the volume's process by the
//!   statuses the agent kept ahead of it: unhealthy where the row it kept reads held or is silent past the restart
//!   grace, or, where it kept none, once the role's unreported run is more than that grace old. A successor's first
//!   status turns the bit at its take where it becomes the row of a role that HOST-HEALTH reads and that row reads
//!   held, as a `Starting` status labelled `held` does. The latch alone turns nothing. The cell holds this final
//!   status in a slot of its own ([`StatusCell`](super::link::StatusCell)), so its publication replaces no
//!   untaken status of its incarnation: the agent receives that status first, as the volume's row at the take's
//!   time, and the final status behind it, in the same turn on the terms of
//!   [`StatusCell::take`](super::link::StatusCell::take), so the bit turns when it turns for a hold that hands over
//!   no final status. A take that the final status's publication keeps out of that slot gives the status that waits
//!   in the first slot, and it returns nothing where none waits there or where another call holds the first slot,
//!   and a later take can give what waits. While that latch stands, a fresh row of its
//!   volume seals no entry, so the latched entry is the volume's one entry in each report, with the two
//!   exceptions above: the report's codec refuses a second
//!   entry of one volume, and the writer would seal no report that held both.
//!   A report leaves the latched entry out as well where the entry does not encode:
//!   [`VolumeEntry::held_unrefused_load`] asks that the entry carries an account, and the codec refuses an account
//!   whose first damage and unit counts disagree.
//!   The second slot holds the final status of a restart refused at a named check or in its lineage arm
//!   ([`Agent::follows`]). The agent receives the restart's `Starting` status first and keeps it, with
//!   its `ended` value, as the volume's row until a later status of the incarnation replaces it. That final status
//!   is stored in no row either.
//!   A row of its own incarnation keeps its status, whichever that is, and loses the Report metadata. Where the
//!   volume's row is of another incarnation, or there is none, the agent writes a `Starting` row of its run with no
//!   entry, labelled `held` where a latch of the volume stood ahead of it, and ends the role's unreported run.
//! - INCARNATION-ORDER: the agent keeps, for each volume, the greatest [`Incarnation`] of a status it took, for as
//!   long as it runs, and drops every later-received status of a lower incarnation before the replay checks: it
//!   changes no row, latch, baseline or progress total. A predecessor's final held status or `Closing` status that
//!   arrives after its successor's then leaves the successor's row and latch, whatever the two processes' ids. Two
//!   of the replay checks compare a status that names a tenure with its volume's baseline of the same incarnation
//!   alone. The third reads no baseline: once the agent took a final held status of the volume's newest
//!   incarnation, it drops a `Starting` status of that incarnation with no entry, whether a latch stands or not. An
//!   agent that restarts holds no incarnation, so the first status it takes of a volume sets the order.
//! - REPORTS-CONFER-NO-AUTHORITY: the agent holds no store client and no device handle. A report, a probe reading
//!   and a heartbeat change the detector's evidence and the values the agent returns.

use std::collections::BTreeMap;

use subtle::ConstantTimeEq;

use super::duties::STATUS_US;
use super::gate::HostGate;
use super::link::{Inbound, Incarnation, Status};
use super::time_namespace;
use crate::failover::arbiter::{Clock, ObserverClass, Partition};
use crate::failover::attachments::InstanceId;
use crate::failover::detect::beat::{self, BeatError, BeatKey, Entry, Header};
use crate::failover::detect::host::{
    Heard, MAX_PROBERS, Nominated, ProbeReply, ProbeRequest, Reading, RepairDemand, SyncBounds,
    Watch, WatchBounds, WatchRefusal,
};
use crate::failover::detect::probe::{self, Keyed, Message, ProbeError, ProbeKey};
use crate::failover::detect::{Failure, Liveness};
use crate::failover::records::{self, Host, ShardRecord, VolumeId};
use crate::failover::report::{
    BuildIdentity, ClockTrust, Detector, Ended, EndedExit, Gauge, Headroom, Health, HeldShape,
    HostState, MAX_ENTRIES, Members, Phase, RecordedRole, RecoveryOutcome, SealError, VolumeEntry,
    Withdrawal, Writer, ended, held_tenure, pending, producer_missing, withdrew,
};
use crate::failover::retire::Target;
use crate::failover::zone_loop::directory::{
    Directory, DirectoryState, HostEntry, HostProjection, Projection,
};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, VolumeState};

/// The restart grace, 60 s.
pub const RESTART_GRACE_US: u64 = 60_000_000;
pub const PROGRESS_US: u64 = 10 * RESTART_GRACE_US;
/// The status staleness bound, three status periods.
pub const STALE_US: u64 = 3 * STATUS_US;
// The zone loop reads a named standby silent only past the time a restarted wait takes to seal its entry again
// (SILENT-STANDBY in `failover::zone_loop::silent`), which it holds as one constant beside its own timers.
const _: () =
    assert!(crate::failover::zone_loop::config::STANDBY_WAIT_US == RESTART_GRACE_US + STALE_US);
const _: () = assert!(super::duties::VIEW_US <= STALE_US);
const _: () = assert!(crate::failover::zone_loop::config::OWNER_REPORT_US == RESTART_GRACE_US);
const _: () = assert!(crate::failover::zone_loop::config::REPORT_PERIOD_FLOOR_US == STALE_US);
const _: () = assert!(2 * crate::storage::page_coverage::FENCE_SPAN_US <= RESTART_GRACE_US);
const _: () = assert!(
    crate::failover::fresh::SETTLE_SPAN_US + crate::storage::page_coverage::FENCE_SPAN_US
        <= RESTART_GRACE_US
);
const _: () = assert!(crate::storage::page_coverage::FENCE_LIMIT_US == PROGRESS_US);
/// The detector's self-suspicion threshold, 3.
pub const SELF_SUSPECT: usize = 3;
/// The observer class of every indirect prober's vote. The directory names no class per host, so every host
/// agent's reading is one class of evidence: a silent or declared suspicion nominates on these votes while every
/// counted vote reads silent or declared and the observer's brake on correlated declarations does not hold, and a
/// gray suspicion, which the arbiter nominates only on votes of two classes, stays unnominated by host probes alone.
pub const PROBER_CLASS: ObserverClass = ObserverClass(1);

pub struct Keys {
    pub own: BeatKey,
    pub probe: ProbeKey,
}

impl Keys {
    pub fn of(host_key: &[u8; 32]) -> Self {
        Self {
            own: BeatKey::derive(host_key),
            probe: ProbeKey::derive(host_key),
        }
    }
}

/// The report's host gauges the caller samples off the agent: `headroom` from `Headroom::sample` and `recovery_io`
/// from `report::host_recovery_io`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostSample {
    pub headroom: Headroom,
    pub recovery_io: Gauge,
}

impl HostSample {
    pub const UNAVAILABLE: Self = Self {
        headroom: Headroom {
            ram: Gauge::Unavailable,
            cpu_load: Gauge::Unavailable,
            iops: Gauge::Unavailable,
            bandwidth: Gauge::Unavailable,
            attachments: Gauge::Unavailable,
            workers: Gauge::Unavailable,
            recovery: Gauge::Unavailable,
        },
        recovery_io: Gauge::Unavailable,
    };
}

/// The seam that carries a sealed host report to its transport. The transport keeps the latest report of each
/// host.
pub trait ReportSink {
    fn deliver(&mut self, report: &[u8]);
}

/// `Synced` pairs the records a caller read with the directory's placement and host projection at `version`.
#[derive(Debug, Clone, Copy)]
pub struct Synced<'a> {
    pub records: &'a [ShardRecord],
    pub directory: &'a Directory<HostProjection>,
}

#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    /// Every status the local processes published since the previous turn, each volume's in the order its cell
    /// gave them: the caller takes a cell twice in a turn and stops at the first `None`
    /// ([`StatusCell::take`](super::link::StatusCell::take)). A heartbeat counts each status's ages
    /// from the previous turn's time. A status withheld for more turns reports a read age below its true age.
    pub statuses: &'a [Status],
    pub other_version_statuses: u64,
    pub unstarted_owners: Option<u64>,
    pub heartbeats: &'a [&'a [u8]],
    pub probes: &'a [&'a [u8]],
    pub sync: Option<Synced<'a>>,
    pub clock: Clock,
    /// The wall clock in microseconds since the Unix epoch, which stamps a sealed report.
    pub wall_us: u64,
    pub host: HostSample,
    /// A volume with the incarnation of its running process, once the caller refused a frame of that process
    /// for its link version: the process stands and its statuses are not read. The turn reads the notice
    /// behind `statuses`: a predecessor's final held status that the same turn takes latches first, and the
    /// notice then starts a count of its own on that latch (HELD-RESTART-LATCH), which ends the latch one
    /// restart grace behind the notice unless the agent takes a `Starting` status labelled `held` of a later
    /// incarnation in that time. It says no phase, and it changes no row, no order of incarnations and nothing
    /// of the host's health. A final held status that arrives in a turn behind its successor's notice latches
    /// with no time running: the caller gives a volume's statuses ahead of its successor's notice, as the
    /// supervisor's shell does, which takes the cell ahead of each start. An agent with a sync reads the
    /// notice by the same rule, and no caller gives one to such an agent.
    pub unread: &'a [(VolumeId, Incarnation)],
    /// The recovery attempts of a shard's volume since the report writer's boot, for a caller that counts
    /// them over the volume's incarnations and gives the count in every turn. A seal lays it into each entry
    /// of that shard and volume whose status says a count, a latched and a retained status's entry among
    /// them, so no report says a lower count than one sealed before it where the caller's count never falls.
    /// Each entry retains its status's attempt count unless the status supplies a count and `attempts` supplies a
    /// replacement for the same shard and volume.
    pub attempts: &'a [(Shard, VolumeId, u32)],
}

impl Inputs<'_> {
    pub const NONE: Inputs<'static> = Inputs {
        statuses: &[],
        other_version_statuses: 0,
        unstarted_owners: None,
        heartbeats: &[],
        probes: &[],
        sync: None,
        clock: Clock::Untrusted,
        wall_us: 0,
        host: HostSample::UNAVAILABLE,
        unread: &[],
        attempts: &[],
    };
}

/// What one turn returns. The caller delivers each message to the process of its volume and retries a delivery
/// the inbox refused.
#[derive(Debug, Default)]
pub struct Outputs {
    pub heartbeats: Vec<(Host, Vec<u8>)>,
    /// The probe requests and replies the turn sealed, each for the host it names.
    pub probes: Vec<(Host, [u8; probe::LEN])>,
    pub messages: Vec<(VolumeId, Inbound)>,
    /// The report the turn sealed, which [`Outputs::deliver`] hands to a [`ReportSink`].
    pub report: Option<Vec<u8>>,
    pub repair: Option<RepairDemand>,
    pub refused: Vec<WatchRefusal>,
    /// The probe messages the turn refused, one per refused message.
    pub probes_refused: Vec<ProbeError>,
    /// Why the writer sealed no report at a turn that reached its due time.
    pub seal_refused: Option<SealError>,
    /// The number of status entries the turn's seal left out of the report: each one [`Agent::own_entry`] or
    /// `VolumeEntry::encode` refused.
    pub entries_refused: u64,
    /// The earliest later time the agent has work at, when one exists.
    pub deadline: Option<u64>,
}

impl Outputs {
    /// Hands the turn's sealed report, when it sealed one, to `sink` as the writer sealed it.
    pub fn deliver(&self, sink: &mut impl ReportSink) {
        if let Some(report) = &self.report {
            sink.deliver(report);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Received {
    status: Status,
    at: u64,
    /// `since` anchors the volume's silence grace period. A status that renews the clock sets it to its receipt
    /// time. Any other status keeps the row's value, else the start of its role's wait for a first status, else
    /// its receipt time.
    since: u64,
    /// The process published the status after the agent's previous turn. This field records that turn's timestamp,
    /// or zero on the agent's first turn.
    published_after: u64,
    /// The row retains the volume's latest qualifying Report metadata. A status qualifies when its phase differs
    /// from `Phase::Standby` and it supplies both an activated tenure and `report_age_us`.
    reported: Option<Reported>,
    held: bool,
    sealed: [u64; 4],
}

/// An owner status's activated tenure and Report age, and the timestamp of the agent's turn before the status
/// arrived.
#[derive(Debug, Clone, Copy)]
struct Reported {
    tenure: (ShardGeneration, ActivatedEpoch),
    age_us: u64,
    published_after: u64,
}

impl Received {
    /// A status is fresh for `stale_us` after its arrival.
    fn fresh_at(&self, now: u64, stale_us: u64) -> bool {
        now.saturating_sub(self.at) <= stale_us
    }
}

#[derive(Debug, Clone, Copy)]
struct Newest {
    volume: VolumeId,
    incarnation: Incarnation,
    shard: Shard,
    accounted: bool,
    /// `ended` stays true for `incarnation` once the agent takes a status of it that [`Agent::final_held`] accepts.
    ended: bool,
}

#[derive(Debug, Clone, Copy)]
struct Unserved {
    role: (Shard, VolumeId),
    starts: u32,
    since: u64,
    turned: bool,
}

#[derive(Debug, Clone, Copy)]
struct Kept {
    nominated: Nominated,
    sent_at: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct Run {
    first: u64,
    last: u64,
}

#[derive(Debug, Clone, Copy)]
struct Gaps {
    gap_us: Option<u64>,
    counted_from: Option<u64>,
    run: Option<Run>,
}

impl Gaps {
    fn opened(&self, now: u64) -> Option<u64> {
        let opened = self.counted_from?.saturating_add(self.gap_us?);
        (now > opened).then_some(opened)
    }

    fn run_at(&self, opened: Option<u64>, grace: u64) -> Option<Run> {
        let free = grace.saturating_mul(2);
        #[cfg(test)]
        let free = if tests::run_ends_with_its_hold() {
            grace
        } else {
            free
        };
        let ended = |last: u64| opened.is_some_and(|at| at >= last.saturating_add(free));
        self.run.filter(|run| !ended(run.last))
    }

    fn bound(first: u64, grace: u64) -> u64 {
        first.saturating_add(grace.saturating_mul(2))
    }

    fn observe(&mut self, now: u64, accepted: bool, grace: u64) {
        if !accepted {
            #[cfg(test)]
            if tests::unstarted() {
                return;
            }
            self.counted_from.get_or_insert(now);
            return;
        }
        if let Some(opened) = self.opened(now) {
            let first = now;
            #[cfg(test)]
            let first = if tests::bound_from_gap() {
                opened
            } else {
                first
            };
            let first = (self.run_at(Some(opened), grace)).map_or(first, |run| run.first);
            self.run = Some(Run { first, last: now });
        }
        self.counted_from = Some(now);
    }

    fn armed(&self, now: u64, grace: u64) -> bool {
        let opened = self.opened(now);
        match self.run_at(opened, grace) {
            None => {
                #[cfg(test)]
                if tests::bound_from_gap() {
                    return opened.is_some_and(|at| now < Self::bound(at, grace));
                }
                opened.is_some()
            }
            Some(run) => {
                let behind = now < run.last.saturating_add(grace);
                now < Self::bound(run.first, grace) && (opened.is_some() || behind)
            }
        }
    }

    fn spent(&self, now: u64, grace: u64) -> bool {
        (self.run).is_some_and(|run| now >= Self::bound(run.first, grace))
    }
}

/// `Left` retains an ended process's exit or final status, or an ended tenure's last status, for a later report.
#[derive(Debug, Clone)]
struct Left {
    volume: VolumeId,
    shard: Shard,
    incarnation: Incarnation,
    kept: Stays,
    /// `sealed` is true once a sealed report carried the exit or the final status's entry.
    sealed: bool,
}

#[derive(Debug, Clone)]
enum Stays {
    Exit(EndedExit),
    Final(Box<Status>, u64),
    /// `Last` holds a tenure's last status and the time the agent took it. When the tenure ended, one of the
    /// status's [`Agent::kept_counts`] exceeded its maximum in `Received::sealed`.
    Last(Box<Status>, u64),
}

impl Left {
    fn exit(&self) -> Option<EndedExit> {
        match &self.kept {
            Stays::Exit(exit) => Some(*exit),
            Stays::Final(..) | Stays::Last(..) => None,
        }
    }

    fn last(&self) -> Option<&Status> {
        match &self.kept {
            Stays::Exit(_) => None,
            Stays::Final(status, _) | Stays::Last(status, _) => Some(status.as_ref()),
        }
    }
}

/// The counts of the last status of a volume's incarnation that added to the progress totals, and the tenure that
/// status named.
#[derive(Debug, Clone, Copy)]
struct Baseline {
    volume: VolumeId,
    incarnation: Incarnation,
    tenure: (ShardGeneration, ActivatedEpoch),
    io: u64,
    completions: u64,
    other_version_frames: u64,
}

/// What [`Agent::ordered`] hands the receipt of a status that its rules take.
struct Ordered {
    /// The place in the agent's `newest` of the status's volume, where the agent took a status of it.
    newest: Option<usize>,
    /// The place in the agent's `baselines` of the volume's baseline, for a status that names a tenure.
    baseline: Option<usize>,
    /// That baseline, where it is of the status's incarnation and tenure.
    same: Option<Baseline>,
}

/// A serving process's volume, incarnation and tenure.
type Peered = (
    VolumeId,
    Incarnation,
    Option<(ShardGeneration, ActivatedEpoch)>,
);

/// `Acked` holds a placed host's kept boot and the greatest sequence verified for that boot.
#[derive(Debug, Clone, Copy)]
struct Acked {
    host: Host,
    boot: [u8; 16],
    highest_stamp: u64,
    sequence: u64,
    at: u64,
}

struct Prepared {
    own: PeerKeys,
    peers: Vec<PeerKeys>,
}

impl Prepared {
    fn peer(&self, host: Host) -> Option<&PeerKeys> {
        let at = self.peers.binary_search_by_key(&host, |peer| peer.host);
        at.ok().map(|at| &self.peers[at])
    }
}

struct PeerKeys {
    host: Host,
    beat: BeatKey,
    probe: ProbeKey,
    keyed: Keyed,
}

impl PeerKeys {
    fn beats_under(&self, beat: &BeatKey) -> bool {
        bool::from(self.beat.0.ct_eq(&beat.0))
    }

    fn probes_under(&self, probe: &ProbeKey) -> bool {
        bool::from(self.probe.0.ct_eq(&probe.0))
    }
}

enum Judged {
    Repeats,
    Takes { beats: Vec<Host>, probes: Vec<Host> },
}

fn others(
    keys: &HostProjection,
    own: Host,
) -> impl Iterator<Item = (Host, BeatKey, ProbeKey)> + '_ {
    let others = keys.hosts().filter(move |host| *host != own);
    others.filter_map(|host| Some((host, keys.heartbeat(host)?, keys.probe(host)?)))
}

pub struct Agent {
    own: Host,
    boot: [u8; 16],
    booted_at_us: u64,
    h: u64,
    watch: Watch,
    keys: Prepared,
    version: Option<u64>,
    listed: bool,
    statuses: Vec<Received>,
    /// The restart grace defaults to [`RESTART_GRACE_US`].
    grace_us: u64,
    /// A received status stays fresh for this many microseconds.
    stale_us: u64,
    /// The time of the last turn, and zero before the first.
    turned_at: u64,
    /// The shards, each with its record's active volume, that the last sync lists with this host owner and a
    /// standby on another host.
    standby_named: Vec<(Shard, VolumeId)>,
    took_over: Vec<(Shard, VolumeId)>,
    /// Each entry pairs a `standby_named` role awaiting status with the timestamp of the first sync in its current
    /// run of consecutive mentions.
    unreported: Vec<(Shard, VolumeId, u64)>,
    /// The shards, each with its record's active volume, that the last sync lists with this host owner or standby.
    roles: Vec<(Shard, VolumeId)>,
    /// The shards, each with its record's active volume, that the last sync lists with this host owner.
    /// `None` before the first accepted sync.
    owned: Option<Vec<(Shard, VolumeId)>>,
    /// The other hosts the last sync's records name, in host order.
    roster: Vec<Host>,
    /// The other hosts of the last sync's placement, in host order.
    placed: Vec<Host>,
    zone: Vec<(Host, Partition)>,
    retired: Vec<Host>,
    /// `acked` stores one entry per host in `placed` with a verified heartbeat, in host order.
    acked: Vec<Acked>,
    sequence: u64,
    beat_at: u64,
    kept: Vec<Kept>,
    /// The host's progress totals: payload and metadata device commands that ended at its processes, done or
    /// failed, and requests those processes answered, as their statuses count them. Each total sums each accepted
    /// status's increase over the last one of the same incarnation and tenure, and the first status of an
    /// incarnation and tenure adds its whole count, what ended before this agent started among it.
    progress: (u64, u64),
    /// The host counts frames its processes dropped for another wire version. For each volume, incarnation and
    /// tenure, the first accepted status adds its full count, and a later status adds its increase above the
    /// highest accepted count.
    other_version_frames: u64,
    /// `other_version_statuses` sums [`Inputs::other_version_statuses`] over the agent's turns.
    other_version_statuses: u64,
    /// One baseline per volume whose process reported to this agent, replaced by a later incarnation or tenure of
    /// the volume and kept while the agent runs.
    baselines: Vec<Baseline>,
    peer_read_at: Option<u64>,
    placed_read_at: Option<u64>,
    /// The fresh serving processes sent the current peer read time, each by its volume, incarnation and tenure, so a
    /// process that restarts on the same volume, or a process that opens another tenure, is sent it again.
    peered: Vec<Peered>,
    /// The storage [`Agent::peer`] lists a turn's serving processes in before the list becomes `peered`.
    serving: Vec<Peered>,
    /// Each suspect's last sent request paired with its request count. The count rotates prober selection for that
    /// suspect. A sync retains entries for hosts named in its records.
    asked: BTreeMap<Host, Asked>,
    /// The sent requests with the prober each went to, and whether an accepted sync has since moved or removed
    /// that prober.
    outstanding: Vec<(ProbeRequest, Host, bool)>,
    /// Whether the last tick returned a repair demand. Self-suspicion lasts until a tick at or after the demand's
    /// deadline returns none, the rule [`Watch::revalidate`] applies to a nomination.
    suspecting: bool,
    writer: Writer,
    build: BuildIdentity,
    instance: Option<InstanceId>,
    /// The final held statuses ([`Agent::final_held`]) that stand latched under HELD-RESTART-LATCH, one per
    /// volume. The latch of a hold on a `collided` or `metadata-failed` load stands with no row of its own in
    /// `statuses`.
    latched: Vec<Status>,
    /// The time the agent took the first `Starting` status labelled `held` that kept a volume's latch since that
    /// latch was set, one entry a volume, each for a volume in `latched`. [`Agent::expire`] ends the latch once
    /// that time is more than the restart grace old.
    carried: Vec<(VolumeId, u64)>,
    /// The time the agent took the first notice of a later incarnation whose statuses are not read
    /// ([`Inputs::unread`]) behind a volume's latch, while neither this count nor the one of `carried` ran on it:
    /// one entry a volume, each for a volume in `latched` that has no entry in `carried`. [`Agent::expire`] ends
    /// the latch once that time is more than the restart grace old, and the first `Starting` status labelled
    /// `held` that keeps the latch takes the entry out ([`Agent::carry`]).
    noticed: Vec<(VolumeId, u64)>,
    /// For each volume, the greatest incarnation of a status the agent took, kept while the agent runs
    /// (INCARNATION-ORDER).
    newest: Vec<Newest>,
    left: Vec<Left>,
    /// The row of each volume whose store the agent's caller said was erased ([`Agent::erased`]), as the row stood
    /// at that word, one a volume. A seal reads its status where it reads a fresh row, and nothing else reads it.
    /// It stays until its status is more than the freshness bound old from its receipt or until the agent takes
    /// a status of its volume, whichever comes first.
    stayed: Vec<Received>,
    unserved: Vec<Unserved>,
    /// Each record of the last sync as HELD-RESTART-LATCH reads it: the shard, the generation, the attempt count and
    /// the active volume where the record names this host owner. `None` before the first accepted sync.
    synced: Option<Vec<Listed>>,
    gaps: Gaps,
}

/// One synced record as [`Agent::stands`] reads it.
type Listed = (Shard, ShardGeneration, u32, Option<VolumeId>);

struct Asked {
    last: ProbeRequest,
    count: u64,
    sent: Vec<(Host, Reading)>,
}

/// Reasons [`Agent::new`] refuses construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unbuilt {
    /// [`time_namespace::check`] rejected the agent process's time namespace.
    TimeNamespace(time_namespace::Refused),
    Watch(WatchRefusal),
}

impl std::fmt::Display for Unbuilt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimeNamespace(refused) => write!(f, "{refused}"),
            Self::Watch(refused) => write!(f, "WatchRefusal::{refused:?}"),
        }
    }
}

impl Agent {
    /// `new` builds the detector with the self-suspicion threshold [`SELF_SUSPECT`] in place of `watch`'s. `boot` is a
    /// nonce drawn fresh at each agent start, and `booted_at_us` the host's wall clock at that start in microseconds
    /// since the Unix epoch, which peers order this host's boots by. `writer` seals the host's reports at the zone's
    /// report period, and `build` is the build identity every report carries.
    ///
    /// # Errors
    ///
    /// [`Agent::new`] checks `time` before validating the watch.
    pub fn new(
        (_gate, time): (&HostGate, &time_namespace::Source<'_>),
        (own, boot, booted_at_us): (Host, [u8; 16], u64),
        watch: WatchBounds,
        keys: Keys,
        (writer, build, instance): (Writer, BuildIdentity, Option<InstanceId>),
    ) -> Result<Self, Unbuilt> {
        time_namespace::check(time).map_err(Unbuilt::TimeNamespace)?;
        let bounds = WatchBounds {
            self_suspect: SELF_SUSPECT,
            ..watch
        };
        let gap_us = bounds.sync.as_ref().map(SyncBounds::gap);
        if gap_us.is_some_and(|gap_us| gap_us >= RESTART_GRACE_US) {
            return Err(Unbuilt::Watch(WatchRefusal::Sync));
        }
        #[cfg(test)]
        let gap_us = gap_us.map(|gap_us| match tests::short_gap() {
            true => 3 * bounds.detect.h,
            false => gap_us,
        });
        Ok(Self {
            own,
            boot,
            booted_at_us,
            h: bounds.detect.h,
            watch: Watch::new(own, boot, bounds).map_err(Unbuilt::Watch)?,
            keys: Prepared {
                own: PeerKeys {
                    host: own,
                    beat: keys.own,
                    probe: keys.probe,
                    keyed: keys.probe.keyed(),
                },
                peers: Vec::new(),
            },
            version: None,
            listed: false,
            statuses: Vec::new(),
            grace_us: RESTART_GRACE_US,
            stale_us: STALE_US,
            turned_at: 0,
            standby_named: Vec::new(),
            took_over: Vec::new(),
            unreported: Vec::new(),
            roles: Vec::new(),
            owned: None,
            roster: Vec::new(),
            placed: Vec::new(),
            zone: Vec::new(),
            retired: Vec::new(),
            acked: Vec::new(),
            sequence: 0,
            beat_at: 0,
            kept: Vec::new(),
            progress: (0, 0),
            other_version_frames: 0,
            other_version_statuses: 0,
            baselines: Vec::new(),
            peer_read_at: None,
            placed_read_at: None,
            peered: Vec::new(),
            serving: Vec::new(),
            asked: BTreeMap::new(),
            outstanding: Vec::new(),
            suspecting: false,
            writer,
            build,
            instance,
            latched: Vec::new(),
            carried: Vec::new(),
            noticed: Vec::new(),
            newest: Vec::new(),
            left: Vec::new(),
            stayed: Vec::new(),
            unserved: Vec::new(),
            synced: None,
            gaps: Gaps {
                gap_us,
                counted_from: None,
                run: None,
            },
        })
    }

    pub fn watch(&self) -> &Watch {
        &self.watch
    }

    /// `turn` receives `now` and all other inputs as values and returns every heartbeat and message in its outputs.
    /// `now` is microseconds on the host's suspend-aware elapsed clock (`CLOCK_BOOTTIME`), the clock its owner
    /// processes read, and never decreases across turns.
    /// A due tick runs before the turn's heartbeats are admitted, as the detector's caller contract asks. The turn
    /// applies `inputs.sync` ahead of `inputs.statuses` (SYNC-BEFORE-STATUS); a sync the detector refuses changes no
    /// state, and the statuses are then judged against the sync the agent kept.
    pub fn turn(&mut self, now: u64, inputs: Inputs<'_>) -> Outputs {
        let mut out = Outputs::default();
        // SYNC-BEFORE-STATUS: the latch rule judges each of the turn's statuses against the turn's own sync.
        let accepted = match inputs.sync.map(|sync| self.sync(sync, now)) {
            Some(Err(refusal)) => {
                out.refused.push(refusal);
                false
            }
            taken => taken.is_some(),
        };
        let grace = self.grace();
        self.gaps.observe(now, accepted, grace);
        let ended = self.gaps.spent(now, grace) && self.watch.declarations() == 0;
        #[cfg(test)]
        let ended = ended && !tests::spent_kept();
        #[cfg(test)]
        let ended = ended
            || tests::rearmed(
                accepted
                    && self.gaps.spent(now, grace)
                    && self.gaps.run.is_some_and(|run| run.last != now),
            );
        if ended {
            self.gaps.run = None;
        }
        let armed = self.gaps.armed(now, grace);
        #[cfg(test)]
        let armed = armed && !tests::unheld();
        self.watch.hold(armed);
        self.expire(now);
        self.receive(inputs.statuses, now);
        for &(volume, incarnation) in inputs.unread {
            self.succeeded(volume, incarnation, now);
        }
        self.other_version_statuses =
            (self.other_version_statuses).saturating_add(inputs.other_version_statuses);
        self.turned_at = now;
        let kept_for = self.watch.reach().saturating_add(self.h);
        (self.outstanding).retain(|(sent, _, _)| sent.issued.saturating_add(kept_for) >= now);
        let asked: Vec<(Host, [u8; 16], ProbeRequest, bool)> = (inputs.probes.iter())
            .filter_map(|bytes| self.received_probe(bytes, now, &mut out))
            .collect();
        let healthy = self.healthy(now);
        if self
            .watch
            .deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            match self.watch.tick(now, inputs.clock, healthy) {
                Ok(repair) => {
                    self.suspecting = repair.is_some();
                    out.repair = repair;
                }
                Err(refusal) => out.refused.push(refusal),
            }
            self.keep();
        }
        for bytes in inputs.heartbeats {
            if let Err(refusal) = self.admit(bytes, now) {
                out.refused.push(refusal);
            }
        }
        for (requester, boot, request, hears) in asked {
            match hears {
                true => self.tell((requester, boot), request, now, &mut out),
                false => self.answer((requester, boot), request, now, inputs.clock, &mut out),
            }
        }
        self.nominate(now, inputs.clock, healthy, &mut out.messages);
        if now >= self.beat_at {
            self.beat(now, healthy, &mut out);
        }
        self.request(&mut out.probes);
        self.peer(now, &mut out.messages);
        if now >= self.writer.due_at() {
            self.seal(now, &inputs, healthy, &mut out);
        }
        let h = self.h;
        let resend = (self.kept.iter())
            .filter_map(|kept| kept.sent_at.map(|at| at.saturating_add(h)))
            .filter(|&at| at > now)
            .min();
        let report_at = Some(self.writer.due_at()).filter(|&at| at > now);
        let wait_end = self.watch.wait_end(now);
        let beat_at = Some(self.beat_at);
        out.deadline = [self.watch.deadline(), beat_at, resend, report_at, wait_end]
            .into_iter()
            .flatten()
            .min();
        out
    }

    /// Decodes one received probe message, passes a bound reply to the detector and returns a request to answer.
    fn received_probe(
        &mut self,
        bytes: &[u8],
        now: u64,
        out: &mut Outputs,
    ) -> Option<(Host, [u8; 16], ProbeRequest, bool)> {
        let keyed = |host: Host| self.keys.peer(host).map(|peer| peer.keyed);
        let decoded = probe::open(bytes, self.own, keyed);
        let (prober, boot, request, reading) = match decoded {
            Err(refusal) => {
                out.probes_refused.push(refusal);
                return None;
            }
            Ok((requester, boot, Message::Request(request))) => {
                return Some((requester, boot, request, false));
            }
            Ok((requester, boot, Message::Ask(request))) => {
                return Some((requester, boot, request, true));
            }
            Ok((prober, boot, Message::Answer(request))) => {
                let heard = Heard { request, prober };
                match boot == self.boot && self.asked.contains_key(&request.suspect) {
                    true => {
                        let refused = self.watch.hear(heard, now).err();
                        (out.refused).extend(refused.filter(|kind| *kind != WatchRefusal::Stale));
                    }
                    false => out.probes_refused.push(ProbeError::Unrequested),
                }
                return None;
            }
            Ok((prober, boot, Message::Reply { request, reading })) => {
                (prober, boot, request, reading)
            }
        };
        let sent = (self.outstanding.iter())
            .position(|&(sent, to, _)| boot == self.boot && (sent, to) == (request, prober));
        let bound = sent.map(|at| self.outstanding.swap_remove(at));
        #[cfg(test)]
        let bound = bound.or_else(|| tests::unbound().then_some((request, prober, false)));
        // After a prober moves, its binding passes only ALIVE. The detector uses the prober's placement at the last
        // sync, so it would attribute DEAD or UNKNOWN to the wrong partition.
        let counts =
            |&(_, _, moved): &(ProbeRequest, Host, bool)| !moved || reading == Reading::Alive;
        if !bound.as_ref().is_some_and(counts) {
            out.probes_refused.push(ProbeError::Unrequested);
            return None;
        }
        let reply = ProbeReply {
            request,
            prober,
            class: PROBER_CLASS,
            reading,
        };
        match self.watch.probe(reply, now) {
            Ok(()) => {
                let asked = self.asked.get_mut(&request.suspect);
                let last = asked.filter(|asked| asked.last == request);
                let sent =
                    last.and_then(|asked| asked.sent.iter_mut().find(|sent| sent.0 == prober));
                if let Some(sent) = sent {
                    sent.1 = match reading {
                        Reading::Dead(failure)
                            if !self.watch.confirms(request.suspect, failure) =>
                        {
                            Reading::Unknown
                        }
                        reading => reading,
                    };
                }
            }
            Err(refusal) => out.refused.push(refusal),
        }
        None
    }

    /// Answers `requester`'s request, echoing the boot nonce it carried, with the detector's reading of its suspect.
    fn answer(
        &mut self,
        (requester, boot): (Host, [u8; 16]),
        request: ProbeRequest,
        now: u64,
        clock: Clock,
        out: &mut Outputs,
    ) {
        let Some(liveness) = self.watch.liveness(request.suspect) else {
            return out.probes_refused.push(ProbeError::Untracked);
        };
        let barred = self.suspecting || !self.watch.trusts(now, clock);
        let hears = self.watch.hears(request.suspect, now);
        let late = !self.watch.observed(request.suspect, now);
        let reading = match reading(liveness) {
            Reading::Dead(_) if barred => Reading::Unknown,
            Reading::Dead(_) if self.watch.returning(request.suspect, now) => Reading::Unknown,
            Reading::Dead(Failure::Silent) if hears && late => Reading::Unknown,
            Reading::Alive if !hears => Reading::Unknown,
            reading => reading,
        };
        let reply = Message::Reply { request, reading };
        let bytes = probe::seal(&reply, boot, self.own, requester, &self.keys.own.keyed);
        out.probes.push((requester, bytes));
    }

    fn tell(
        &self,
        (requester, boot): (Host, [u8; 16]),
        request: ProbeRequest,
        now: u64,
        out: &mut Outputs,
    ) {
        let acked = (self.acked).binary_search_by_key(&request.suspect, |acked| acked.host);
        let age = acked.ok().map(|at| now.saturating_sub(self.acked[at].at));
        if self.watch.hearing(request.suspect, age, now) {
            let answer = Message::Answer(request);
            let bytes = probe::seal(&answer, boot, self.own, requester, &self.keys.own.keyed);
            out.probes.push((requester, bytes));
        }
    }

    /// PROBE-OUTSIDE-PARTITION selects at most [`MAX_PROBERS`] recipients for `request`. `sent` holds the
    /// recipients of the last request about the suspect, in that request's order, each with the reading the
    /// detector took from it, a DEAD reading only where it confirms the observer's suspicion. The first DEAD
    /// answerers of distinct partitions, at most [`Watch::quorum`] and at most `MAX_PROBERS - 1`, keep a place
    /// and lead this request's order. The remaining places, one or more, rotate over groups of the other
    /// candidates: one group per partition, and a second one for a partition's hosts that the directory lists
    /// retired, behind every group of other hosts. Each candidate ranks by its place in its group, then by its
    /// group's place in that order. `count` is the number of requests sent about the suspect so far. The group
    /// window starts at the first group and moves by the count of remaining places each request. The host place
    /// within each group starts at this host's number and moves by one once the window has covered every group.
    fn probers(&self, request: &ProbeRequest, count: u64, sent: &[(Host, Reading)]) -> Vec<Host> {
        let candidates: Vec<(Host, Partition)> = (self.watch.placement().iter())
            .filter(|&&(host, partition)| {
                host != self.own && host != request.suspect && partition != request.partition
            })
            .copied()
            .collect();
        let placed = |answerer: Host| {
            candidates
                .iter()
                .copied()
                .find(|(host, _)| *host == answerer)
        };
        let heard = sent.iter().find(|(_, reading)| *reading == Reading::Alive);
        let heard = heard.and_then(|&(answerer, _)| placed(answerer));
        let mut kept: Vec<(Host, Partition)> = heard.into_iter().collect();
        let alive = kept.len();
        for &(answerer, reading) in sent {
            if let (Reading::Dead(_), Some((host, partition))) = (reading, placed(answerer))
                && kept.len() - alive < self.watch.quorum()
                && kept.len() < MAX_PROBERS - 1
                && kept[alive..].iter().all(|&(_, held)| held != partition)
            {
                kept.push((host, partition));
            }
        }
        let free = MAX_PROBERS.saturating_sub(kept.len());
        let recent = |host: Host| {
            let acked = self.acked.binary_search_by_key(&host, |acked| acked.host);
            acked.is_ok_and(|at| {
                self.turned_at.saturating_sub(self.acked[at].at) <= self.watch.reach()
            })
        };
        let unit = |&(host, partition): &(Host, Partition)| {
            let retired = self.retired.binary_search(&host).is_ok();
            (2 * u8::from(retired) + u8::from(!recent(host)), partition.0)
        };
        let mut units: BTreeMap<(u8, u32), (usize, usize)> = BTreeMap::new();
        for class in 0..4 {
            let listed = candidates.iter().map(unit);
            for unit in listed.filter(|unit| unit.0 == class) {
                let order = units.len();
                units.entry(unit).or_insert((order, 0)).1 += 1;
            }
        }
        let sweep = units.len().div_ceil(free.max(1)).max(1) as u64;
        let window = (count % sweep) as usize * free;
        let lead = (count / sweep).wrapping_add(self.own.get());
        let rotated =
            |at: usize, by: u64, len: usize| (at + len - (by % len as u64) as usize) % len;
        let mut seen = BTreeMap::new();
        let mut ranked: Vec<(usize, usize, Host)> = (candidates.iter())
            .map(|candidate| {
                let (order, size) = units[&unit(candidate)];
                let at = seen.entry(unit(candidate)).or_insert(0);
                let rank = rotated(*at, lead, size);
                *at += 1;
                (
                    rank,
                    rotated(order, window as u64, units.len()),
                    candidate.0,
                )
            })
            .filter(|&(_, _, host)| kept.iter().all(|&(held, _)| held != host))
            .collect();
        ranked.sort_unstable();
        ranked.truncate(free);
        let kept = kept.into_iter().map(|(host, _)| host);
        kept.chain(ranked.into_iter().map(|(_, _, host)| host))
            .collect()
    }

    fn request(&mut self, probes: &mut Vec<(Host, [u8; probe::LEN])>) {
        let current: Vec<ProbeRequest> = self.watch.probes().collect();
        for request in current {
            let (count, sent) = match self.asked.get(&request.suspect) {
                Some(asked) if asked.last == request => continue,
                Some(asked) => (asked.count, &asked.sent[..]),
                None => (0, &[][..]),
            };
            let probers = self.probers(&request, count, sent);
            for &prober in &probers {
                let message = Message::Request(request);
                probes.push((
                    prober,
                    probe::seal(&message, self.boot, self.own, prober, &self.keys.own.keyed),
                ));
                self.outstanding.push((request, prober, false));
            }
            let (message, asks) = (Message::Ask(request), self.watch.asks(request.suspect));
            for &(host, partition) in self.watch.placement() {
                if asks && host != self.own && partition != request.partition {
                    let keyed = &self.keys.own.keyed;
                    probes.push((
                        host,
                        probe::seal(&message, self.boot, self.own, host, keyed),
                    ));
                }
            }
            let asked = Asked {
                last: request,
                count: count.wrapping_add(1),
                sent: (probers.into_iter())
                    .map(|prober| (prober, Reading::Unknown))
                    .collect(),
            };
            (self.asked).insert(request.suspect, asked);
        }
    }

    fn seal(&mut self, now: u64, inputs: &Inputs<'_>, healthy: bool, out: &mut Outputs) {
        // The passes take candidates for the roles the last sync lists, then for every other role, one that no sync
        // ever listed among them: before the first accepted sync each role is in the second pass. A stale start
        // that began short stands between the two, behind the listed pass's latches but for a collided or a
        // metadata-failed load's latch that no row seals, which follows the second pass. The latch of a
        // hold on a collided or metadata-failed load stands at its volume's fresh row if that row is no final held
        // status and would itself seal, and follows both passes where no such row stands, even for a listed role.
        // Every other latch stands behind its pass's rows, whether its volume's row is fresh or stale. Below the cap
        // all sealing candidates fit. At the cap the listing that a latch behind both passes adds takes no place
        // from either pass, and a listed latch behind its own pass's rows can take the last place ahead of an
        // unlisted row.
        let listed = |status: &&Status| self.roles.contains(&(status.shard, status.volume));
        // A held restart's final status seals its entry only from its latch, which stands outside the freshness rule.
        #[cfg(test)]
        let planted = tests::fresh_latch();
        #[cfg(not(test))]
        let planted = false;
        let agent = &*self;
        let standing = move |held: &&Status| {
            !planted || (agent.fresh(now)).any(|status| status.volume == held.volume)
        };
        // A volume gives a report at most one candidate, since the report's codec refuses a second entry of one
        // volume: the status kept of it for a later report, else its latch, else its row. A stale row gives one only
        // for a start that began short, and a row that is a final held status gives none. A row that stayed behind
        // an erased store (`Agent::erased`) gives one as a fresh row does, behind the fresh rows of its pass: its
        // volume holds no kept status, no latch and no row. The first `MAX_ENTRIES`
        // candidates that seal are the report's.
        let (entries, refused): (Vec<VolumeEntry>, u64) = {
            // What a candidate seals: its status's own entry, or the one the agent makes for a start that began
            // short, with the status's phase and exit label, where that entry encodes.
            let seals = |status: &Status| {
                let short = || VolumeEntry::unobserved(status.volume, status.shard);
                let mut own =
                    Self::own_entry(status).or_else(|| self.began_short(status).then(short))?;
                let counted = (inputs.attempts.iter())
                    .find(|(shard, volume, _)| (own.shard, own.volume) == (*shard, *volume));
                if let (Some((_, _, total)), Some(count)) =
                    (counted, own.recovery.attempts.as_mut())
                {
                    *count = *total;
                }
                if own.waiting_takeover() {
                    let waited = status.sampled_us.and_then(|at| now.checked_sub(at));
                    let age = own.recovery.age_us.zip(waited);
                    let kept = own.recovery.outcome != Some(RecoveryOutcome::Refused)
                        || self.nominates(&own, now, inputs.clock, healthy);
                    own.recovery.age_us =
                        (age.filter(|_| kept)).and_then(|(age, waited)| age.checked_add(waited));
                }
                let entry = Self::stamped(status, own);
                let left = (self.left.iter()).find_map(|left| {
                    let later = (left.volume, left.shard) == (status.volume, status.shard)
                        && left.incarnation < status.incarnation;
                    left.exit().filter(|_| later)
                });
                let carrying = left.map(|exit| VolumeEntry {
                    ended_exit: Some(exit),
                    ..entry
                });
                carrying
                    .filter(|entry| entry.encode().is_ok())
                    .or_else(|| entry.encode().is_ok().then_some(entry))
            };
            // The latch of a hold on a collided or metadata-failed load stands at the place of its volume's fresh row
            // where that row is no final held status and seals an entry: its status took no row, so the latch then
            // costs its volume no place that the row holds, and a row that seals no entry gives its latch no place.
            // No other latch stands at a row.
            let stands_at = |row: &Status| {
                let hold = |held: &Status| held.volume == row.volume && Self::unrefused_hold(held);
                (self.latched.iter()).any(hold) && !Self::final_held(row) && seals(row).is_some()
            };
            let placed = |held: &&Status| {
                (self.fresh(now)).any(|row| row.volume == held.volume && stands_at(row))
            };
            // Every other latch stands behind the rows of its own pass, while its volume's row is fresh and once it
            // is stale. Where its final status took the volume's row, the row that the status replaced may have
            // sealed no entry. Where its final status left a row of its own incarnation as it stood, the row gives
            // none beside the latch. Behind the pass's rows the latch costs none
            // of them a place. The latch of a hold on a collided or metadata-failed load with no row to stand at
            // leaves its pass: its status took no row, so it adds a listing and stands behind the candidates of both
            // passes, where it costs no row of either a place. Of two such latches the listed one stands first and can
            // take the last place.
            let keeps_pass = |held: &&Status| !Self::unrefused_hold(held);
            let placeless = |first: bool, keeps: bool| {
                (self.latched.iter()).filter(move |held| {
                    listed(held) == first
                        && keeps_pass(held) == keeps
                        && standing(held)
                        && !placed(held)
                })
            };
            let stayed = || {
                let fresh = |kept: &&Received| kept.fresh_at(now, self.stale_us);
                (self.stayed.iter().filter(fresh)).map(|kept| &kept.status)
            };
            let pass = |first: bool| {
                (self.fresh(now).filter(move |row| listed(row) == first))
                    .chain(stayed().filter(move |row| listed(row) == first))
                    .filter_map(|row| {
                        match (self.latched.iter()).find(|held| held.volume == row.volume) {
                            Some(held) => stands_at(row).then_some(held),
                            None => (!Self::final_held(row)).then_some(row),
                        }
                    })
                    .chain(placeless(first, true))
            };
            let begun = || {
                let stale = |kept: &&Received| !kept.fresh_at(now, self.stale_us);
                let unlatched = |status: &&Status| {
                    !(self.latched.iter()).any(|held| held.volume == status.volume)
                };
                (self.statuses.iter().filter(stale).map(|kept| &kept.status))
                    .filter(|status| self.began_short(status))
                    .filter(unlatched)
            };
            let waits = |left: &&Left| {
                let last = |other: &Left| {
                    other.volume == left.volume && matches!(other.kept, Stays::Last(..))
                };
                matches!(left.kept, Stays::Final(..)) && self.left.iter().any(last)
            };
            let finals = |first: bool| {
                (self.left.iter().filter(|left| !waits(left)))
                    .filter_map(Left::last)
                    .filter(move |last| listed(last) == first)
            };
            let unkept = |status: &&Status| {
                !(finals(true).chain(finals(false))).any(|last| last.volume == status.volume)
            };
            let rows = (pass(true).chain(begun()).chain(pass(false)))
                .chain(placeless(true, false).chain(placeless(false, false)))
                .filter(unkept);
            let entries = (finals(true).chain(rows).chain(finals(false)))
                .filter_map(seals)
                .take(MAX_ENTRIES)
                .collect();
            // The count runs over every fresh row, every row that stayed behind an erased store while it is as
            // fresh, and every standing latch, whatever place the passes give it.
            let read = (self.fresh(now).chain(stayed()))
                .filter(|row| !Self::final_held(row))
                .chain(self.latched.iter().filter(standing));
            let left_out = read.filter(|status| status.entry.is_some() && seals(status).is_none());
            (entries, left_out.count() as u64)
        };
        out.entries_refused = refused;
        // A waiting process's entry and a final held entry, a held restart's or a held load's, whose process has ended,
        // produce no owned role's entry. Neither does the final entry of an incarnation that ended ahead of serving
        // (EARLY-END in `recover`), whose process has ended too: an entry with no tenure whose phase is none of
        // `Standby`, `Parked` and `Held`.
        #[cfg(test)]
        let credited = tests::early_credit();
        #[cfg(not(test))]
        let credited = false;
        #[cfg(test)]
        let held_credited = tests::held_credit();
        #[cfg(not(test))]
        let held_credited = false;
        let ended_early = |entry: &VolumeEntry| {
            let stands = matches!(
                entry.phase,
                Some(Phase::Standby | Phase::Parked | Phase::Held)
            );
            entry.tenure.is_none() && !stands && !credited
        };
        let produced = (self.owned.as_ref()).map(|owned| {
            producer_missing(owned.iter().map(|&(shard, volume)| {
                (entries.iter()).any(|entry| {
                    (entry.shard, entry.volume) == (shard, volume)
                        && entry.phase != Some(Phase::Standby)
                        && match entry.held_shape() {
                            None => true,
                            Some(HeldShape::BumpUnsent | HeldShape::Load) => held_credited,
                            Some(_) => false,
                        }
                        && !ended_early(entry)
                })
            }))
        });
        let clock = match self.watch.trusts(now, inputs.clock) {
            true => ClockTrust::Trusted,
            false => ClockTrust::Untrusted,
        };
        let host = HostState {
            build: self.build,
            headroom: inputs.host.headroom,
            health: Some(if healthy {
                Health::Healthy
            } else {
                Health::Unhealthy
            }),
            detector: Detector {
                clock: Some(clock),
                ..Detector::of(&self.watch.census())
            },
            producer_missing: produced.unwrap_or(Members::Unavailable),
            recovery_io: inputs.host.recovery_io,
            instance: self.instance,
            entries_refused: Some(refused),
            other_version_frames: Some(self.other_version_frames),
            other_version_statuses: Some(self.other_version_statuses),
            unstarted_owners: inputs.unstarted_owners,
        };
        match self.writer.seal(&host, &entries, inputs.wall_us, now) {
            Ok(report) => {
                for left in self.left.iter_mut().filter(|left| !left.sealed) {
                    let carries = |entry: &VolumeEntry| {
                        entry.volume == left.volume
                            && match &left.kept {
                                Stays::Exit(exit) => entry.ended_exit == Some(*exit),
                                Stays::Final(..) => entry.tenure.is_none(),
                                Stays::Last(last, _) => entry.tenure == last.tenure,
                            }
                    };
                    left.sealed = entries.iter().any(carries);
                }
                for kept in &mut self.statuses {
                    let own = Self::own_entry(&kept.status).filter(|own| own.tenure.is_some());
                    let carried = own.and_then(|own| {
                        let same = |entry: &&VolumeEntry| {
                            (entry.volume, entry.tenure) == (own.volume, own.tenure)
                        };
                        entries.iter().find(same).map(Self::kept_counts)
                    });
                    for (sealed, carried) in kept.sealed.iter_mut().zip(carried.unwrap_or([0; 4])) {
                        *sealed = (*sealed).max(carried);
                    }
                }
                (self.left).retain(|left| !(left.sealed && left.last().is_some()));
                out.report = Some(report);
            }
            Err(refusal) => out.seal_refused = Some(refusal),
        }
    }

    fn nominates(&self, entry: &VolumeEntry, now: u64, clock: Clock, healthy: bool) -> bool {
        self.kept.iter().any(|kept| {
            let nominated = &kept.nominated;
            nominated.shard == entry.shard
                && held_tenure(nominated.nomination.target) == entry.tenure
                && self.watch.stands(nominated, now, clock, healthy)
        })
    }

    fn began_short(&self, status: &Status) -> bool {
        let role = (status.shard, status.volume);
        let owned = (self.owned.as_ref()).is_some_and(|owned| owned.contains(&role));
        let early = matches!(status.phase, Phase::Starting | Phase::Recovering);
        let again = (self.unserved.iter()).any(|kept| kept.role == role && kept.starts > 1);
        let unentered = status.tenure.is_none() && status.entry.is_none();
        owned && early && unentered && (status.ended == Some(Ended::Held) || again)
    }

    /// A report carries `own` with `status.phase` and `status.ended`.
    fn stamped(status: &Status, own: VolumeEntry) -> VolumeEntry {
        VolumeEntry {
            phase: Some(status.phase),
            ended: status.ended,
            ..own
        }
    }

    /// The entry of `status` where it is the status's own: it names the status's volume and shard, and its
    /// tenure and role fit the status's tenure and phase. `None` for a status with no entry and for an entry
    /// that is not the status's own, which a seal leaves out. It holds the entry against its status alone:
    /// it does not say whether the receipt takes the status, which [`Agent::ordered`] answers, and it does
    /// not say whether the entry encodes under the status's phase and exit label, without which a seal
    /// leaves out an entry this function returns. `Agent::takes`, which the supervisor's sealer calls, asks
    /// all three. The supervisor's shell asks this function alone, for the cause of a withdrawal that its
    /// record states: a cause is the status's where its entry is.
    pub(crate) fn own_entry(status: &Status) -> Option<VolumeEntry> {
        let entry = VolumeEntry {
            ended_exit: None,
            ..status.entry?
        };
        let tenure = match status.tenure {
            Some(tenure) => entry.tenure == Some(tenure),
            None if status.phase == Phase::Held && entry.tenure.is_some() => {
                status.ended == Some(Ended::Held)
                    && status
                        .target
                        .is_some_and(|target| entry.tenure == held_tenure(target))
                    && entry.held_shape().is_some()
            }
            None if status.phase == Phase::Standby && entry.tenure.is_some() => {
                entry.waiting_takeover()
            }
            None => status.phase == Phase::Parked || entry.tenure.is_none(),
        };
        let waiting = status.phase != Phase::Standby
            || (status.tenure.is_none()
                && (entry.tenure.is_none() || entry.waiting_takeover())
                && entry.serving.is_none()
                && matches!(
                    entry.role,
                    Some(RecordedRole::Standby | RecordedRole::Unrecorded)
                ));
        let own = tenure && waiting && (entry.volume, entry.shard) == (status.volume, status.shard);
        own.then_some(entry)
    }

    /// Whether the receipt of the next turn takes `status` and a seal can carry its entry, for an agent that is
    /// given no sync, read against the agent as it stands, with nothing changed: the receipt's order and
    /// replay rules take the status ([`Agent::ordered`], with which `receive` opens each status), the entry
    /// is the status's own ([`Agent::own_entry`]) and it encodes under the status's phase and exit label
    /// ([`Agent::stamped`]). This function writes no rule of its own, and the case
    /// `takes_answers_for_each_status_as_the_receipt_and_the_seal_then_do` holds its answer to what the agent
    /// does with each status. Under a sync that
    /// does not support a final held status the receipt sets no latch of it and no seal carries it
    /// ([`Agent::stands`]), and this function answers true: its one caller is the supervisor's sealer, whose
    /// agent is given none and which no default build holds. That caller asks for
    /// each status of a turn ahead of that turn, and the first one's receipt changes no answer for the second
    /// by the order in which the supervisor's shell fills the cell: it publishes the running incarnation's
    /// statuses alone, a final one it hands over behind that incarnation's end among them, and takes the cell
    /// ahead of each start, so a cell gives two statuses in one turn only
    /// as its first slot's status and then the final held status that follows it ([`Agent::follows`]), which
    /// names no tenure, carries an entry and is of no lower incarnation. The cell itself keeps no such order:
    /// from one filled with a `Starting` status of a later incarnation and then a final held status of an
    /// earlier one, this function answers true for the second and `receive` drops it.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the supervisor's sealer alone calls it")
    )]
    pub(crate) fn takes(&self, status: &Status) -> bool {
        let seals = |own| Self::stamped(status, own).encode().is_ok();
        self.ordered(status).is_some() && Self::own_entry(status).is_some_and(seals)
    }

    /// Whether `status` is the final status of an incarnation that ended held, as
    /// [`hand_over`](super::recover::hand_over) gives it to the agent: phase `Held` with no tenure, the exit label
    /// `held` and an entry with a tenure that [`Agent::own_entry`] accepts, which is an entry of a held shape
    /// ([`VolumeEntry::held_shape`]).
    fn final_held(status: &Status) -> bool {
        status.phase == Phase::Held
            && status.tenure.is_none()
            && status.ended == Some(Ended::Held)
            && Self::own_entry(status).is_some_and(|entry| entry.tenure.is_some())
    }

    /// Whether `status` is the final status of a bring-up held on a warm load that ended `collided` or
    /// `metadata-failed` ([`VolumeEntry::held_unrefused_load`]), which takes no status row and latches where
    /// [`Agent::latch`] latches a final held status (HELD-RESTART-LATCH).
    pub(super) fn unrefused_hold(status: &Status) -> bool {
        Self::final_held(status)
            && status
                .entry
                .is_some_and(|entry| entry.held_unrefused_load())
    }

    fn diagnostic(status: &Status) -> bool {
        let shape = status.entry.and_then(|entry| entry.held_shape());
        let refusal = matches!(shape, Some(HeldShape::Lineage | HeldShape::Refusal));
        refusal && Self::final_held(status)
    }

    pub(super) fn follows(status: &Status) -> bool {
        status.phase == Phase::Held && (Self::diagnostic(status) || Self::unrefused_hold(status))
    }

    /// HELD-RESTART-LATCH for one received status that passed INCARNATION-ORDER and the replay checks: a final held
    /// status latches, replacing its volume's latch, and every other status of the volume clears the volume's
    /// latch but one: a `Starting` status with no entry that carries the exit label `held` and a later incarnation
    /// than the latch's leaves the latch, and [`Agent::expire`] clears it once the first such status, taken at
    /// `now`, is more than the restart grace old. A final held status that no record of the last sync supports
    /// ([`Agent::stands`]) sets no latch and clears the volume's, as that sync would have cleared it; before the first
    /// sync every final held status the agent takes latches. `receive` calls this for a status that names no tenure
    /// and [`Agent::unlatch`] for a status that names one, which is no final held status.
    fn latch(&mut self, status: &Status, now: u64) {
        let at = (self.latched.iter()).position(|held| held.volume == status.volume);
        let stands = |view: &Vec<Listed>| view.iter().any(|listed| Self::stands(status, listed));
        let latches = Self::final_held(status) && self.synced.as_ref().is_none_or(stands);
        let starting = status.phase == Phase::Starting && status.entry.is_none();
        let carries = |held: &Status| {
            starting && status.ended == Some(Ended::Held) && status.incarnation > held.incarnation
        };
        match (latches, at) {
            (true, Some(at)) => {
                self.latched[at] = *status;
                self.carried.retain(|&(volume, _)| volume != status.volume);
                self.noticed.retain(|&(volume, _)| volume != status.volume);
            }
            (true, None) => self.latched.push(*status),
            (false, Some(at)) if carries(&self.latched[at]) => {
                self.carry(status.volume, now);
            }
            (false, Some(_)) => self.unlatch(status.volume),
            (false, None) => {}
        }
    }

    /// Starts the restart grace of the latch of `volume` at `now`, where it does not run: the first `Starting`
    /// status labelled `held` of a later incarnation starts it, in the place of a notice's count where one runs,
    /// and no later such status and no notice renews it.
    fn carry(&mut self, volume: VolumeId, now: u64) {
        if !(self.carried.iter()).any(|&(of, _)| of == volume) {
            self.carried.push((volume, now));
            self.noticed.retain(|&(of, _)| of != volume);
        }
    }

    /// HELD-RESTART-LATCH for a process of `volume` that runs as `incarnation` and whose statuses the caller
    /// cannot read ([`Inputs::unread`]): where a latch of a lower incarnation of the volume stands and neither
    /// count runs on it, the notice starts a count of its own at `now`, which no later notice renews.
    /// [`Agent::expire`] ends the latch once that count is more than the restart grace old, where the agent
    /// took no `Starting` status labelled `held` of a later incarnation in that time ([`Agent::carry`]).
    fn succeeded(&mut self, volume: VolumeId, incarnation: Incarnation, now: u64) {
        let older = |held: &Status| held.volume == volume && held.incarnation < incarnation;
        let counts = |counts: &[(VolumeId, u64)]| counts.iter().any(|&(of, _)| of == volume);
        if self.latched.iter().any(older) && !counts(&self.carried) && !counts(&self.noticed) {
            self.noticed.push((volume, now));
        }
    }

    fn expire(&mut self, now: u64) {
        let (grace, stale_us) = (self.grace(), self.stale_us);
        (self.stayed).retain(|kept| kept.fresh_at(now, stale_us));
        (self.left).retain(|left| match &left.kept {
            Stays::Exit(_) => true,
            Stays::Final(_, taken) | Stays::Last(_, taken) => now.saturating_sub(*taken) <= grace,
        });
        let expired: Vec<VolumeId> = (self.carried.iter().chain(&self.noticed))
            .filter(|&&(_, at)| now.saturating_sub(at) > grace)
            .map(|&(volume, _)| volume)
            .collect();
        for volume in expired {
            self.unlatch(volume);
        }
    }

    /// Clears the latch of `volume` where one stands, and the time its restart grace counts from, with the time
    /// of a notice's count.
    fn unlatch(&mut self, volume: VolumeId) {
        if let Some(at) = (self.latched.iter()).position(|held| held.volume == volume) {
            self.latched.swap_remove(at);
        }
        self.carried.retain(|&(of, _)| of != volume);
        self.noticed.retain(|&(of, _)| of != volume);
    }

    /// Ends what the agent holds of `volume` beyond a fresh status: its latch with the grace that runs on it
    /// (HELD-RESTART-LATCH), and each exit, final status and last status that the agent kept of the volume for a
    /// later report. The caller says so where the store those statuses spoke of was erased under an agent that
    /// runs on, as the lab build's supervisor does where its record reads emptied by a `reset`. The volume's row
    /// leaves the rows, so the receipt of a later status, the health bit and a heartbeat read no row of the
    /// volume, and its status stays for the seal alone: each later report carries its entry, as the status gave
    /// it, while the status is at most the freshness bound old from its receipt and the agent has taken no later
    /// status of the volume, which ends it as a status that takes a row ends the row's. A final held status seals
    /// from its latch alone, so behind the call it seals no entry. The entry says what its status said of the
    /// store ahead of the call and nothing of the store behind it; the agent makes no store act and no device
    /// act, of this entry as of every other. The order of
    /// incarnations (INCARNATION-ORDER), the baselines, the progress totals and the counts of refused frames
    /// stay: they are the agent's boot's and its processes' and not the store's, so a late status of an
    /// incarnation below the volume's newest is dropped behind the call as ahead of it. The one caller's agent is
    /// given no sync. Under a sync the call leaves the roles and their unreported runs as they stand, and
    /// HOST-HEALTH reads no row of the volume until the agent takes its next status, a held one included.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the supervisor's sealer alone calls it")
    )]
    pub(crate) fn erased(&mut self, volume: VolumeId) {
        self.unlatch(volume);
        (self.left).retain(|left| left.volume != volume);
        let row = (self.statuses.iter()).position(|kept| kept.status.volume == volume);
        if let Some(at) = row {
            (self.stayed).retain(|kept| kept.status.volume != volume);
            self.stayed.push(self.statuses.remove(at));
        }
    }

    /// Whether the agent holds at `now` a status of `volume` that stayed behind its caller's word that the
    /// volume's store was erased ([`Agent::erased`]) and whose entry a seal at `now` can carry: the status is at
    /// most the freshness bound old, it is no final held status, its entry is its own ([`Agent::own_entry`]) and
    /// it encodes under the status's phase and exit label ([`Agent::stamped`]). The supervisor's sealer asks
    /// behind the turn that said the word, for the line its shell says of the entries of the erased cycle.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the supervisor's sealer alone calls it")
    )]
    pub(crate) fn stays(&self, volume: VolumeId, now: u64) -> bool {
        let seals = |status: &Status| {
            let encodes = |own| Self::stamped(status, own).encode().is_ok();
            !Self::final_held(status) && Self::own_entry(status).is_some_and(encodes)
        };
        (self.stayed.iter()).any(|kept| {
            kept.status.volume == volume && kept.fresh_at(now, self.stale_us) && seals(&kept.status)
        })
    }

    /// Whether a record of the last sync supports the latch of `held`: it lists this host owner of the latch's
    /// volume at the status's target or one attempt above it, where a committed bump leaves the record, or it is a
    /// record of the shard older than the target, a view from before the restart's read.
    fn stands(held: &Status, &(shard, generation, attempts, owned): &Listed) -> bool {
        let Some(read) = held.target.filter(|_| shard == held.shard) else {
            return false;
        };
        let older = (generation, attempts) < (read.generation, read.attempts);
        let at_or_bumped = generation == read.generation
            && (attempts == read.attempts || Some(attempts) == read.attempts.checked_add(1));
        older || (at_or_bumped && owned == Some(held.volume))
    }

    fn passed(left: &Left, &(shard, generation, attempts, owned): &Listed) -> bool {
        let Some(exit) = left.exit() else {
            return false;
        };
        let (exited, epoch) = exit.tenure;
        let next = (epoch.get() / 2).saturating_add(1);
        shard == left.shard && owned.is_some() && (generation, attempts) > (exited, next)
    }

    /// The receipt's order and replay rules for `status`, read against the agent as it stands, with nothing
    /// changed: `None` for a status the receipt drops, and for a status it takes the places it goes on from.
    /// Each rule stands here alone: [`Agent::receive`] opens each status with this function and
    /// [`Agent::takes`] answers from it. The receipt drops
    ///
    /// - a status of an incarnation below its volume's newest (INCARNATION-ORDER);
    /// - a `Starting` status with no entry, of an incarnation whose final held status the agent took;
    /// - a status of an earlier tenure than its incarnation's baseline;
    /// - a sample of that baseline's tenure whose `io` or `completions` fell.
    ///
    /// It reads the status's volume, incarnation, phase, tenure and counts, and whether it carries an entry.
    /// It does not hold an entry against its status ([`Agent::own_entry`]), it does not say whether a seal
    /// carries the entry, and it does not say whether the status takes its volume's row or a latch: a final
    /// held status latches before the first sync and where a record of the last sync supports it, and
    /// otherwise sets no latch and clears the volume's ([`Agent::latch`], [`Agent::stands`]), and the one of
    /// a hold on a collided or metadata-failed load takes no row.
    fn ordered(&self, status: &Status) -> Option<Ordered> {
        // INCARNATION-ORDER: a status of an incarnation below the volume's newest is a predecessor's late one.
        let newest = (self.newest.iter()).position(|kept| kept.volume == status.volume);
        let older = newest.is_some_and(|at| status.incarnation < self.newest[at].incarnation);
        #[cfg(test)]
        let older = older && !tests::unordered(older);
        let replayed = status.phase == Phase::Starting
            && status.entry.is_none()
            && newest.is_some_and(|at| {
                let kept = &self.newest[at];
                kept.ended && kept.incarnation == status.incarnation
            });
        if older || replayed {
            return None;
        }
        // Every baseline holds a tenure, so the two checks below read the volume's baseline for a status that names
        // a tenure and pass a status that names none. The replay check above needs no tenure.
        let baseline = (status.tenure)
            .and_then(|_| (self.baselines.iter()).position(|kept| kept.volume == status.volume));
        let previous = baseline
            .map(|at| self.baselines[at])
            .filter(|last| last.incarnation == status.incarnation);
        // A status of an earlier tenure than its incarnation's baseline, or a same-tenure sample whose counts
        // fell, is a replay or a reordering: it changes neither the row, the baseline nor the progress totals.
        let earlier =
            previous.is_some_and(|last| status.tenure.is_some_and(|new| new < last.tenure));
        let same = previous.filter(|last| status.tenure == Some(last.tenure));
        let fell =
            same.is_some_and(|last| status.io < last.io || status.completions < last.completions);
        if earlier || fell {
            return None;
        }
        Some(Ordered {
            newest,
            baseline,
            same,
        })
    }

    fn receive(&mut self, statuses: &[Status], now: u64) {
        for status in statuses {
            let Some(Ordered {
                newest,
                baseline,
                same,
            }) = self.ordered(status)
            else {
                continue;
            };
            // A status the receipt takes ends the row that stayed of its volume behind an erased store.
            (self.stayed).retain(|kept| kept.status.volume != status.volume);
            let latched = (self.latched.iter()).find(|held| held.volume == status.volume);
            let first = newest.is_none_or(|at| status.incarnation > self.newest[at].incarnation);
            let ended = Self::final_held(status);
            let run = match newest {
                Some(at) => {
                    let kept = &mut self.newest[at];
                    kept.accounted &= !first;
                    kept.ended = ended || (kept.ended && !first);
                    (kept.incarnation, kept.shard) = (status.incarnation, status.shard);
                    at
                }
                None => {
                    self.newest.push(Newest {
                        volume: status.volume,
                        incarnation: status.incarnation,
                        shard: status.shard,
                        accounted: false,
                        ended,
                    });
                    self.newest.len() - 1
                }
            };
            let stood = latched.is_some();
            match status.tenure {
                // A status without a tenure counts no tenure's progress and leaves the baseline and the totals to
                // the last tenure's status: a replay of that status then reads as the same sample. It alone can
                // be a final held status.
                None => self.latch(status, now),
                // A status that names a tenure clears its volume's latch. A `Standby` one counts no progress
                // either and leaves the baseline and the totals the same way.
                Some(tenure) => {
                    self.unlatch(status.volume);
                    if status.phase != Phase::Standby {
                        let (io, completions) =
                            same.map_or((0, 0), |last| (last.io, last.completions));
                        self.progress.0 = (self.progress.0).saturating_add(status.io - io);
                        self.progress.1 =
                            (self.progress.1).saturating_add(status.completions - completions);
                        let frames = same.map_or(0, |last| last.other_version_frames);
                        let gained = status.other_version_frames.saturating_sub(frames);
                        self.other_version_frames =
                            self.other_version_frames.saturating_add(gained);
                        let next = Baseline {
                            volume: status.volume,
                            incarnation: status.incarnation,
                            tenure,
                            io: status.io,
                            completions: status.completions,
                            other_version_frames: status.other_version_frames.max(frames),
                        };
                        match baseline {
                            Some(at) => self.baselines[at] = next,
                            None => self.baselines.push(next),
                        }
                    }
                }
            }
            if Self::holds(status) || status.phase == Phase::Parked {
                let row =
                    (self.statuses.iter_mut()).find(|kept| kept.status.volume == status.volume);
                if let Some(kept) = row {
                    kept.reported = None;
                }
            }
            // The final status of a hold on a collided or metadata-failed load stops here, behind `latch`: the
            // volume's row and its role's unreported run stay as they stood, so HOST-HEALTH dates the process by
            // the statuses the agent kept before it.
            if Self::unrefused_hold(status) {
                continue;
            }
            let row = (self.statuses.iter()).position(|kept| kept.status.volume == status.volume);
            let last = row
                .map(|at| &self.statuses[at])
                .filter(|kept| kept.status.shard == status.shard)
                .and_then(|kept| kept.reported);
            let mut taken = *status;
            if Self::diagnostic(status) {
                let own = |at: usize| self.statuses[at].status.incarnation == status.incarnation;
                if row.is_some_and(own) {
                    continue;
                }
                taken = Status {
                    ended: stood.then_some(Ended::Held),
                    ..Status::idle(status.shard, status.volume, status.run(), Phase::Starting)
                };
            }
            // The row is built behind the checks, so a status they drop is copied nowhere.
            let activated =
                (taken.tenure).filter(|(_, a)| a.is_activated() && taken.phase != Phase::Standby);
            let own = activated
                .zip(taken.report_age_us)
                .map(|(tenure, age_us)| Reported {
                    tenure,
                    age_us,
                    published_after: self.turned_at,
                });
            let role = (status.shard, status.volume);
            let renews = self.renews(status, first, run, now);
            #[cfg(test)]
            let renews = renews || tests::unbounded(!renews);
            let since = match renews {
                true => now,
                false => {
                    let turned =
                        (self.unserved.iter()).find(|kept| kept.role == role && kept.turned);
                    let anchor = (self.statuses.iter())
                        .find(|kept| (kept.status.shard, kept.status.volume) == role);
                    let waited = (self.unreported.iter())
                        .find(|&&(shard, volume, _)| (shard, volume) == role);
                    turned
                        .map(|kept| kept.since)
                        .or(anchor.map(|kept| kept.since))
                        .or(waited.map(|&(.., since)| since))
                        .unwrap_or(now)
                }
            };
            let stood = row
                .map(|at| &self.statuses[at])
                .is_some_and(|kept| kept.status.shard == status.shard && kept.held);
            let held = match Self::suspended(&taken) {
                true => stood,
                false => Self::holds(&taken),
            };
            let standing = row
                .map(|at| &self.statuses[at])
                .filter(|kept| kept.status.shard == status.shard);
            let continued = standing.filter(|kept| {
                (kept.status.incarnation, kept.status.tenure) == (status.incarnation, status.tenure)
            });
            let received = Received {
                status: taken,
                at: now,
                since,
                published_after: self.turned_at,
                reported: own.or(last),
                held,
                sealed: continued.map_or([0; 4], |kept| kept.sealed),
            };
            let ended = standing.filter(|kept| continued.is_none() && Self::counts_unsealed(kept));
            if let Some(last) = ended.map(|kept| kept.status) {
                self.keep_last(last, now);
            }
            match row {
                Some(at) => {
                    let kept = &mut self.statuses[at];
                    let left = (kept.status.shard, kept.status.volume);
                    if left != role && self.standby_named.contains(&left) {
                        self.unreported.push((left.0, left.1, kept.since));
                    }
                    *kept = received;
                }
                None => self.statuses.push(received),
            }
            (self.unreported).retain(|&(shard, volume, _)| (shard, volume) != role);
            self.leave(status, now);
        }
    }

    fn suspended(status: &Status) -> bool {
        Self::own_entry(status).is_some_and(|own| own.withdrawal == Some(Withdrawal::Suspend))
    }

    fn held_short(status: &Status) -> bool {
        let ended = matches!(
            status.phase,
            Phase::Recovering | Phase::Withdrawn | Phase::Closing
        );
        status.tenure.is_none()
            && status.ended == Some(Ended::Held)
            && ended
            && Self::own_entry(status).is_some_and(|entry| entry.tenure.is_none())
    }

    /// Returns the counts of `entry` that keep a tenure's last status for a sealed report: refused capture starts,
    /// failed reads, failed writes and unanswered commands, in that order.
    fn kept_counts(entry: &VolumeEntry) -> [u64; 4] {
        let refused = entry.captures.refused.unwrap_or(0);
        let errors = [
            (entry.read_failed, entry.read_errors),
            (entry.write_failed, entry.write_errors),
        ];
        let [reads, writes] =
            errors.map(|(wide, byte)| wide.map(u64::from).or(byte.map(u64::from)).unwrap_or(0));
        let unanswered = entry.unanswered.map_or(0, u64::from);
        [refused, reads, writes, unanswered]
    }

    fn counts_unsealed(kept: &Received) -> bool {
        let own = Self::own_entry(&kept.status).filter(|own| own.tenure.is_some());
        let counts = own.as_ref().map_or([0; 4], Self::kept_counts);
        #[cfg(test)]
        let counts = tests::refused_alone(counts);
        (counts.iter().zip(kept.sealed)).any(|(count, sealed)| *count > sealed)
    }

    /// The next sealed report uses `last` in place of the volume's row. In `left`, `last` replaces any final status
    /// or earlier tenure's last status for that volume.
    fn keep_last(&mut self, last: Status, now: u64) {
        (self.left).retain(|left| !(left.volume == last.volume && left.last().is_some()));
        let own = Self::own_entry(&last);
        if own.is_some_and(|entry| Self::stamped(&last, entry).encode().is_ok()) {
            self.left.push(Left {
                volume: last.volume,
                shard: last.shard,
                incarnation: last.incarnation,
                kept: Stays::Last(Box::new(last), now),
                sealed: false,
            });
        }
    }

    fn leave(&mut self, status: &Status, now: u64) {
        let own = Self::own_entry(status);
        let held =
            |left: &Left| left.volume == status.volume && matches!(left.kept, Stays::Final(..));
        if Self::held_short(status) {
            (self.left).retain(|left| !held(left));
            if own.is_some_and(|entry| Self::stamped(status, entry).encode().is_ok()) {
                self.left.push(Left {
                    volume: status.volume,
                    shard: status.shard,
                    incarnation: status.incarnation,
                    kept: Stays::Final(Box::new(*status), now),
                    sealed: false,
                });
            }
        } else if status.tenure.is_some() {
            (self.left).retain(|left| !held(left));
        }
        let Some((entry, exit)) = own.and_then(|entry| Some((entry, entry.exit?))) else {
            return;
        };
        let at = (self.left.iter())
            .position(|kept| kept.volume == status.volume && kept.exit().is_some());
        let kept = at
            .and_then(|at| {
                let kept = &self.left[at];
                Some((kept.shard, kept.incarnation, kept.exit()?))
            })
            .filter(|&(shard, incarnation, left)| {
                shard == status.shard
                    && incarnation == status.incarnation
                    && Some(left.tenure) == entry.tenure
                    && left.exit.operation == exit.operation
            });
        if kept.is_some_and(|(.., left)| ended(&left.exit) || pending(exit.status)) {
            return;
        }
        let left = (entry.tenure)
            .filter(|_| withdrew(exit.status))
            .map(|tenure| Left {
                volume: status.volume,
                shard: status.shard,
                incarnation: status.incarnation,
                kept: Stays::Exit(EndedExit {
                    exit,
                    tenure,
                    withdrawal: entry.withdrawal,
                }),
                sealed: false,
            });
        let view = self.synced.as_deref().unwrap_or_default();
        let admitted = |left: &Left| !view.iter().any(|listed| Self::passed(left, listed));
        let left = left.filter(|left| kept.is_some() || admitted(left));
        let reported = || Self::stamped(status, entry).encode().is_ok();
        match (left, at) {
            (None, None) => {}
            _ if !reported() => {}
            (Some(left), Some(at)) => self.left[at] = left,
            (Some(left), None) => self.left.push(left),
            (None, Some(at)) => {
                self.left.swap_remove(at);
            }
        }
    }

    fn renews(&mut self, status: &Status, first: bool, run: usize, now: u64) -> bool {
        let role = (status.shard, status.volume);
        let owner = (self.owned.as_ref()).is_some_and(|owned| owned.contains(&role));
        if status.served() {
            if owner {
                self.newest[run].accounted = true;
                (self.unserved).retain(|kept| kept.role != role);
                (self.took_over).retain(|kept| *kept != role);
            }
            return true;
        }
        let turned = owner && self.count(run, now, true);
        !turned && (first || status.phase != Phase::Starting)
    }

    fn count(&mut self, run: usize, now: u64, judged: bool) -> bool {
        let grace = self.grace();
        let Newest {
            shard,
            volume,
            accounted,
            ..
        } = &mut self.newest[run];
        let (role, start) = ((*shard, *volume), !std::mem::replace(accounted, true));
        match (self.unserved.iter_mut()).find(|kept| kept.role == role) {
            Some(kept) => {
                if start {
                    kept.starts = kept.starts.saturating_add(1);
                    let looped = kept.starts > 2 && now.saturating_sub(kept.since) > grace;
                    kept.turned |= judged && looped;
                }
                kept.turned
            }
            None => {
                if start {
                    self.unserved.push(Unserved {
                        role,
                        starts: 1,
                        since: now,
                        turned: false,
                    });
                }
                false
            }
        }
    }

    fn judge(&self, directory: &Directory<HostProjection>) -> Result<Judged, WatchRefusal> {
        let (own, held) = (&self.keys.own, self.version);
        if held.is_some_and(|held| directory.version() < held) {
            return Err(WatchRefusal::Version);
        }
        let listed = directory.keys();
        let keys = |host: Host| listed.heartbeat(host).zip(listed.probe(host));
        let sealed =
            |(beat, probe): (BeatKey, ProbeKey)| own.beats_under(&beat) && own.probes_under(&probe);
        if !keys(own.host).is_none_or(sealed) {
            return Err(WatchRefusal::Miskeyed);
        }
        if held == Some(directory.version()) {
            let mut peers = self.keys.peers.iter();
            let repeats = others(listed, own.host).all(|(host, beat, probe)| {
                let peer = peers.next().filter(|peer| peer.host == host);
                peer.is_some_and(|peer| peer.beats_under(&beat) && peer.probes_under(&probe))
            });
            let same = repeats && peers.next().is_none() && keys(own.host).is_some() == self.listed;
            let zone = directory.zone_hosts().map(Self::listed);
            return match same && zone.eq(self.zone.iter().copied()) {
                true => Ok(Judged::Repeats),
                false => Err(WatchRefusal::Divergent),
            };
        }
        let (mut beats, mut probes) = (Vec::new(), Vec::new());
        for peer in &self.keys.peers {
            let next = keys(peer.host);
            if next.is_some_and(|(beat, _)| !peer.beats_under(&beat)) {
                beats.push(peer.host);
            }
            if next.is_none_or(|(_, probe)| !peer.probes_under(&probe)) {
                probes.push(peer.host);
            }
        }
        #[cfg(test)]
        if tests::first_keys(held.is_some()) {
            return Ok(Judged::Repeats);
        }
        Ok(Judged::Takes { beats, probes })
    }

    fn take(&mut self, directory: &Directory<HostProjection>, beats: &[Host]) {
        self.version = Some(directory.version());
        self.listed = directory.keys().heartbeat(self.own).is_some();
        self.zone.clear();
        (self.zone).extend(directory.zone_hosts().map(Self::listed));
        self.keys.peers.clear();
        let taken = others(directory.keys(), self.own).map(|(host, beat, probe)| PeerKeys {
            host,
            beat,
            probe,
            keyed: probe.keyed(),
        });
        self.keys.peers.extend(taken);
        (self.acked).retain(|acked| beats.binary_search(&acked.host).is_err());
    }

    fn listed(entry: &HostEntry) -> (Host, Partition) {
        (entry.host, entry.placement.partition)
    }

    fn sync(&mut self, sync: Synced<'_>, now: u64) -> Result<(), WatchRefusal> {
        let named = sync.records.iter().flat_map(|r| [Some(r.owner), r.standby]);
        let mut named: Vec<Host> = named.flatten().collect();
        named.sort_unstable();
        let placement: Vec<(Host, Partition)> = (sync.directory.zone_hosts())
            .filter(|entry| entry.placed(named.binary_search(&entry.host).is_ok()))
            .map(Self::listed)
            .collect();
        let judged = self.judge(sync.directory)?;
        let (beats, probes): (&[Host], &[Host]) = match &judged {
            Judged::Repeats => (&[], &[]),
            Judged::Takes { beats, probes } => (beats, probes),
        };
        // Only a sent request reads its prober's partition before the sync.
        let before = match self.outstanding.is_empty() {
            true => Vec::new(),
            false => self.watch.placement().to_vec(),
        };
        (self.watch).sync_rekeyed(sync.records, &placement, (beats, probes), now)?;
        let retired = |entry: &&HostEntry| entry.state == DirectoryState::Retired;
        self.retired.clear();
        let retired = sync.directory.zone_hosts().filter(retired);
        self.retired.extend(retired.map(|entry| entry.host));
        (self.outstanding).retain(|(_, prober, _)| probes.binary_search(prober).is_err());
        if matches!(judged, Judged::Takes { .. }) {
            self.take(sync.directory, beats);
        }
        let own = self.own;
        let partition = |placement: &[(Host, Partition)], prober: Host| {
            (placement.iter())
                .find(|(host, _)| *host == prober)
                .map(|(_, p)| *p)
        };
        let after = self.watch.placement();
        for (_, prober, moved) in &mut self.outstanding {
            let stayed =
                partition(&before, *prober).is_some_and(|p| partition(after, *prober) == Some(p));
            *moved |= !stayed;
        }
        let role = |r: &ShardRecord| (r.shard, r.active);
        self.standby_named.clear();
        let named = |r: &&ShardRecord| r.owner == own && r.standby.is_some_and(|s| s != own);
        (self.standby_named).extend(sync.records.iter().filter(named).map(role));
        self.roles.clear();
        let held = |r: &&ShardRecord| r.owner == own || r.standby == Some(own);
        (self.roles).extend(sync.records.iter().filter(held).map(role));
        // HELD-RESTART-LATCH: a latch stands while a record of the sync supports it, and the agent keeps the sync's
        // records in that reading for a final status that arrives later. A sync with no record of the shard keeps no
        // latch for it.
        let mut view = self.synced.take().unwrap_or_default();
        view.clear();
        view.reserve(sync.records.len());
        for record in sync.records {
            let owned = (record.owner == own).then_some(record.active);
            let listed = (record.shard, record.generation, record.attempts, owned);
            if owned.is_some() {
                (self.left).retain(|left| !(left.sealed && Self::passed(left, &listed)));
            }
            view.push(listed);
        }
        (self.latched).retain(|held| view.iter().any(|listed| Self::stands(held, listed)));
        let latched = &self.latched;
        (self.carried).retain(|&(volume, _)| latched.iter().any(|held| held.volume == volume));
        (self.noticed).retain(|&(volume, _)| latched.iter().any(|held| held.volume == volume));
        self.synced = Some(view);
        let mut owned = self.owned.take().unwrap_or_default();
        let gained: Vec<(Shard, VolumeId)> = (sync.records.iter())
            .filter(|r| r.owner == own)
            .map(role)
            .filter(|role| !owned.contains(role))
            .collect();
        owned.clear();
        owned.extend(sync.records.iter().filter(|r| r.owner == own).map(role));
        (self.unserved).retain(|kept| owned.contains(&kept.role));
        (self.took_over).retain(|kept| owned.contains(kept));
        let nominated = |r: &&ShardRecord| {
            self.kept.iter().any(|kept| {
                let target = kept.nominated.nomination.target;
                kept.sent_at.is_some()
                    && kept.nominated.shard == r.shard
                    && target.generation == r.generation
                    && target.attempts.checked_add(1) == Some(r.attempts)
            })
        };
        let taken = (sync.records.iter())
            .filter(|r| r.owner == own && gained.contains(&role(r)))
            .filter(nominated)
            .map(role);
        (self.took_over).extend(taken);
        for kept in &mut self.newest {
            kept.accounted &= owned.contains(&(kept.shard, kept.volume));
        }
        self.owned = Some(owned);
        for role in gained {
            let standing = (self.newest.iter()).position(|kept| (kept.shard, kept.volume) == role);
            if let Some(run) = standing {
                self.count(run, now, false);
            }
        }
        // A status of a role the records no longer list stays for the restart grace, so the fresh-status readers keep
        // the entry of a process that still runs, and a row that is a latch's own final status stays for as long as
        // that latch stands, so HOST-HEALTH reads the held process when a later sync lists the role again. A latch
        // keeps no other row of its volume, and the latch of a hold on a collided or metadata-failed load keeps
        // none: its status took none.
        let (roles, latched, grace) = (&self.roles, &self.latched, self.grace());
        self.statuses.retain(|kept| {
            roles.contains(&(kept.status.shard, kept.status.volume))
                || latched.contains(&kept.status)
                || now.saturating_sub(kept.at) <= grace
        });
        // A standby-named role that stays named and unreported keeps its original `since`, so repeated syncs
        // preserve its grace deadline.
        let (before, statuses) = (std::mem::take(&mut self.unreported), &self.statuses);
        let reported =
            |role| (statuses.iter()).any(|kept| (kept.status.shard, kept.status.volume) == role);
        self.unreported = (self.standby_named.iter())
            .filter(|&&role| !reported(role))
            .map(|&(shard, volume)| {
                let since = (before.iter())
                    .find(|&&(s, v, _)| (s, v) == (shard, volume))
                    .map_or(now, |&(.., since)| since);
                (shard, volume, since)
            })
            .collect();
        // Consecutive records often name one owner and standby pair, so a host equal to one of the last two listed
        // is skipped before the sort removes the other repeats.
        self.roster.clear();
        let named = sync.records.iter().flat_map(|r| [Some(r.owner), r.standby]);
        for host in named.flatten().filter(|host| *host != own) {
            if !self
                .roster
                .iter()
                .rev()
                .take(2)
                .any(|listed| *listed == host)
            {
                self.roster.push(host);
            }
        }
        self.roster.sort_unstable();
        self.roster.dedup();
        let roster = &self.roster;
        (self.asked).retain(|suspect, _| roster.binary_search(suspect).is_ok());
        self.placed.clear();
        let placement = self.watch.placement().iter();
        (self.placed).extend(placement.map(|(host, _)| *host).filter(|host| *host != own));
        self.placed.sort_unstable();
        let placed = &self.placed;
        (self.acked).retain(|acked| placed.binary_search(&acked.host).is_ok());
        let targets: Vec<(Shard, Target)> = match self.kept.is_empty() {
            true => Vec::new(),
            false => (sync.records.iter())
                .filter(|r| r.standby == Some(own))
                .map(|r| (r.shard, Target::of(r)))
                .collect(),
        };
        self.kept.retain(|kept| {
            let n = kept.nominated;
            targets.contains(&(n.shard, n.nomination.target))
        });
        Ok(())
    }

    /// Admits one heartbeat through [`Watch::admit`], which authenticates it once under the agent's keys, and records
    /// the sender's boot and sequence for the acknowledgment of the next heartbeat to it.
    fn admit(&mut self, bytes: &[u8], now: u64) -> Result<(), WatchRefusal> {
        let keys = &self.keys;
        let key = |host: Host| keys.peer(host).map(|peer| peer.beat);
        let kept = |host, boot, highest_stamp, sequence| Acked {
            host,
            boot,
            highest_stamp,
            sequence,
            at: now,
        };
        let (acked, outside) = match self.watch.admit(bytes, key, now) {
            Ok(h) => (kept(h.host, h.boot, h.booted_at_us, h.sequence), None),
            Err((_, Some(o))) if self.placed.binary_search(&o.host).is_ok() => {
                (kept(o.host, o.boot, o.booted_at_us, o.sequence), Some(o))
            }
            Err((refusal, _)) => return Err(refusal),
        };
        let admitted_by_table = outside.is_none();
        let acks_recent_heartbeat = (outside.as_ref()).is_some_and(|o| o.acks_recent_heartbeat);
        let advanced = match self
            .acked
            .binary_search_by_key(&acked.host, |kept| kept.host)
        {
            Ok(at) => {
                let kept = &mut self.acked[at];
                let later_boot = acked.highest_stamp > kept.highest_stamp;
                if kept.boot == acked.boot {
                    let raised = acked.sequence > kept.sequence;
                    kept.sequence = kept.sequence.max(acked.sequence);
                    kept.at = if raised { now } else { kept.at };
                    raised
                } else if admitted_by_table || later_boot || acks_recent_heartbeat {
                    *kept = Acked {
                        highest_stamp: kept.highest_stamp.max(acked.highest_stamp),
                        ..acked
                    };
                    true
                } else {
                    false
                }
            }
            Err(at) => {
                self.acked.insert(at, acked);
                true
            }
        };
        let Some(outside) = outside else {
            return Ok(());
        };
        if advanced {
            self.placed_read_at = self.placed_read_at.max(outside.read_at);
        }
        Err(WatchRefusal::Beat(BeatError::Sender))
    }

    fn fresh(&self, now: u64) -> impl Iterator<Item = &Status> + '_ {
        let stale_us = self.stale_us;
        (self.statuses.iter())
            .filter(move |kept| kept.fresh_at(now, stale_us))
            .map(|kept| &kept.status)
    }

    /// The host health bit at `now` under HOST-HEALTH. A process holds while its status shows the phase `Held`, or
    /// carries the exit label `Held` in a phase other than `Serving`; a withdrawal label `suspend` in the entry
    /// that [`Agent::own_entry`] returns for the status overrides both. A process is silent when its row's silence,
    /// counted from `Received::since`, exceeds the agent's restart grace, [`RESTART_GRACE_US`] unless a test set
    /// another. A `Parked` or `Closing` row is exempt from silence while its own receipt is at most [`STALE_US`]
    /// old.
    pub fn healthy(&self, now: u64) -> bool {
        let grace = self.grace();
        let unserved = |role: (Shard, VolumeId)| {
            #[cfg(test)]
            let planted = tests::unmarked(self.took_over.contains(&role));
            #[cfg(not(test))]
            let planted = false;
            !planted && self.took_over.contains(&role)
        };
        // A process that died before its first status reached the agent leaves its role unreported.
        let unreported = (self.unreported.iter()).any(|&(shard, volume, since)| {
            now.saturating_sub(since) > grace && !unserved((shard, volume))
        });
        let quiet = |kept: &Received| {
            let status = &kept.status;
            let held = kept.held;
            let pauses = matches!(status.phase, Phase::Parked | Phase::Closing);
            let aside = pauses && kept.fresh_at(now, self.stale_us);
            #[cfg(test)]
            let aside = aside || tests::unbounded(pauses && !aside);
            let silent = now.saturating_sub(kept.since) > grace && !aside;
            held || silent
        };
        let named = |kept: &Received| {
            let role = (kept.status.shard, kept.status.volume);
            (self.standby_named).contains(&role) && !unserved(role)
        };
        let unhealthy = unreported || (self.statuses.iter()).any(|kept| quiet(kept) && named(kept));
        #[cfg(test)]
        let unhealthy = unhealthy || tests::any_hold(self.statuses.iter().any(quiet));
        !unhealthy
    }

    fn grace(&self) -> u64 {
        self.grace_us
    }

    fn holds(status: &Status) -> bool {
        let held = status.phase == Phase::Held
            || (status.ended == Some(Ended::Held) && status.phase != Phase::Serving);
        held && !Self::suspended(status)
    }

    /// Sets the restart grace. `sync` keeps a status
    /// whose role the records no longer list, and whose volume holds no latch that keeps it, while its receipt is at
    /// most the grace
    /// old. [`Agent::expire`] ends a latch once the first `Starting` status labelled `held` that kept it is more than
    /// the grace old. It ends a latch as well once the first notice that started a count of its own on it
    /// ([`Agent::succeeded`]) is more than the grace old, where the agent took no such status in that time.
    /// [`Agent::healthy`] classifies a process as silent when its
    /// row's silence, counted from
    /// [`Received::since`], exceeds the grace, with a `Parked` or `Closing` row exempt while its own receipt is
    /// fresh, and counts a standby-named role with no status once the first sync in the
    /// role's current run of consecutive mentions is that old. A smaller grace therefore counts a status or a run
    /// already older than it at the next `healthy` call, and the next accepted sync evicts a status already older than
    /// it that only the grace kept. [`STALE_US`] keeps its value, so under a grace below it a sync evicts such a status
    /// while it is still fresh.
    #[cfg(test)]
    pub(crate) fn set_restart_grace(&mut self, grace_us: u64) {
        self.grace_us = grace_us;
    }

    #[cfg(test)]
    pub(crate) fn set_stale(&mut self, stale_us: u64) {
        self.stale_us = stale_us;
    }

    fn keep(&mut self) {
        let same = |kept: &Kept, nominated: &Nominated| {
            kept.nominated.shard == nominated.shard
                && kept.nominated.nomination.target == nominated.nomination.target
        };
        let published = self.watch.published();
        #[cfg(test)]
        {
            // The mutant's clear changes the kept set when it drops a nomination the last tick did not publish or
            // returns a sent one to unsent.
            let rebuilt = |kept: &Kept| {
                kept.sent_at.is_none() && published.iter().any(|nominated| same(kept, nominated))
            };
            if tests::published_only(!self.kept.iter().all(rebuilt)) {
                self.kept.clear();
            }
        }
        for nominated in published {
            match self.kept.iter_mut().find(|kept| same(kept, nominated)) {
                Some(kept) => kept.nominated = *nominated,
                None => self.kept.push(Kept {
                    nominated: *nominated,
                    sent_at: None,
                }),
            }
        }
    }

    fn nominate(
        &mut self,
        now: u64,
        clock: Clock,
        healthy: bool,
        messages: &mut Vec<(VolumeId, Inbound)>,
    ) {
        let h = self.h;
        let (watch, statuses, roles) = (&self.watch, &self.statuses, &self.roles);
        let stale_us = self.stale_us;
        for kept in &mut self.kept {
            if kept.sent_at.is_some_and(|at| now < at.saturating_add(h)) {
                continue;
            }
            let revalidated = watch.revalidate(&kept.nominated, now, clock, healthy);
            #[cfg(test)]
            let revalidated = revalidated.or_else(|| {
                tests::unrevalidated().then(|| crate::failover::detect::host::Revalidated {
                    shard: kept.nominated.shard,
                    target: kept.nominated.nomination.target,
                    until_us: now.saturating_add(h),
                })
            });
            let Some(witness) = revalidated else {
                continue;
            };
            let standby = statuses.iter().find(|received| {
                received.fresh_at(now, stale_us)
                    && received.status.shard == witness.shard
                    && roles.contains(&(witness.shard, received.status.volume))
                    && received.status.phase == Phase::Standby
            });
            if let Some(received) = standby {
                messages.push((received.status.volume, Inbound::Nominate(witness)));
                kept.sent_at = Some(now);
            }
        }
    }

    fn entry(&self, received: &Received, now: u64, healthy: bool) -> Option<Entry> {
        let status = &received.status;
        let waited = now.saturating_sub(received.published_after);
        if status.phase == Phase::Standby {
            return None;
        }
        let kept = !healthy && !Self::holds(status) && status.phase != Phase::Parked;
        let ((generation, epoch), report_age_us) = match received.reported.filter(|_| kept) {
            Some(last) => {
                let since = now.saturating_sub(last.published_after);
                (last.tenure, last.age_us.saturating_add(since))
            }
            None => {
                let age = status.report_age_us;
                (
                    status.tenure.filter(|(_, a)| a.is_activated())?,
                    age.map_or(u64::MAX, |age| age.saturating_add(waited)),
                )
            }
        };
        // A tenure is retired when its own entry reads its volume from Retired on, or when the last sync names
        // another volume active for a shard this host still holds a role on.
        let displaced = (self.roles.iter())
            .any(|&(shard, volume)| shard == status.shard && volume != status.volume);
        let retired = displaced
            || (Self::own_entry(status))
                .and_then(|entry| entry.volume_state)
                .is_some_and(|state| state >= records::VolumeState::Retired);
        Some(Entry {
            shard: status.shard,
            generation,
            epoch,
            volume: if retired {
                VolumeState::Retired
            } else {
                VolumeState::Active
            },
            report_age_us,
            read_age_us: status.read_age_us.map(|age| age.saturating_add(waited)),
        })
    }

    fn beat(&mut self, now: u64, healthy: bool, out: &mut Outputs) {
        // The roles of the last sync come first, so a status the sync kept for an unlisted role
        // takes a place only after every listed one has its own.
        #[cfg(test)]
        let planted = tests::kept_order();
        #[cfg(not(test))]
        let planted = false;
        let listed = |received: &&Received| {
            planted || (self.roles).contains(&(received.status.shard, received.status.volume))
        };
        let grace = self.grace();
        let rows = || {
            (self.statuses.iter())
                .filter(|received| !healthy || received.fresh_at(now, self.stale_us))
        };
        let entries: Vec<_> = (rows().filter(listed))
            .chain(rows().filter(|received| !listed(received)))
            .filter_map(|received| self.entry(received, now, healthy))
            .filter(|entry| healthy || entry.report_age_us <= grace)
            .take(beat::MAX_ENTRIES)
            .collect();
        let pending =
            (self.fresh(now)).fold(0_u64, |sum, status| sum.saturating_add(status.pending));
        let (io, completions) = self.progress;
        self.sequence += 1;
        let mut bytes = [0; beat::MAX_LEN];
        let own = self.own;
        // The placement holds every host the records name, since a sync refuses a named peer without a placement.
        let placement = self.watch.placement();
        out.heartbeats.reserve(placement.len());
        for &(peer, _) in placement.iter().filter(|(host, _)| *host != own) {
            let acked = self.acked.binary_search_by_key(&peer, |acked| acked.host);
            let acked = acked.ok().map(|at| &self.acked[at]);
            let header = Header {
                host: self.own,
                boot: self.boot,
                booted_at_us: self.booted_at_us,
                sequence: self.sequence,
                ack: acked.map_or(0, |acked| acked.sequence),
                io,
                completions,
                pending,
                ack_boot: acked.map_or([0; 16], |acked| acked.boot),
                healthy,
            };
            match beat::encode(&header, &entries, peer, &self.keys.own.beat, &mut bytes) {
                Ok(len) => out.heartbeats.push((peer, bytes[..len].to_vec())),
                Err(refusal) => out.refused.push(WatchRefusal::Beat(refusal)),
            }
        }
        if let Err(refusal) = self.watch.sent(self.sequence, now) {
            out.refused.push(refusal);
        }
        self.beat_at = now.saturating_add(self.h);
    }

    /// Sends the detector's peer read time to each fresh serving process not yet sent it, and to every one when the
    /// read time changes. A process is its status's volume, incarnation and tenure, and the agent remembers only the
    /// processes whose fresh status shows them serving.
    fn peer(&mut self, now: u64, messages: &mut Vec<(VolumeId, Inbound)>) {
        let read_at = self.watch.peer_read_at().max(self.placed_read_at);
        if read_at != self.peer_read_at {
            self.peer_read_at = read_at;
            self.peered.clear();
        }
        if read_at.is_none() {
            return;
        }
        let mut serving = std::mem::take(&mut self.serving);
        serving.clear();
        let fresh = (self.statuses.iter()).filter(|kept| kept.fresh_at(now, self.stale_us));
        serving.extend(
            fresh
                .filter(|kept| kept.status.phase == Phase::Serving)
                .map(|kept| {
                    (
                        kept.status.volume,
                        kept.status.incarnation,
                        kept.status.tenure,
                    )
                }),
        );
        for &(volume, ..) in serving
            .iter()
            .filter(|process| !self.peered.contains(process))
        {
            messages.push((volume, Inbound::Peer { read_at }));
        }
        self.serving = std::mem::replace(&mut self.peered, serving);
    }
}

/// The reply reading of a detector's liveness reading.
fn reading(liveness: Liveness) -> Reading {
    match liveness {
        Liveness::Alive => Reading::Alive,
        Liveness::Dead(suspicion) => Reading::Dead(suspicion.failure),
        Liveness::Unknown => Reading::Unknown,
    }
}

#[cfg(test)]
#[path = "agent_health_tests.rs"]
mod health_tests;
#[cfg(test)]
#[path = "agent_keys_tests.rs"]
mod keys_tests;
#[cfg(test)]
#[path = "agent_tests.rs"]
pub(crate) mod tests;
