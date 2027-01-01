//! The status builder: a zone loop feeds it one tick's survey rows, the records it read and the reports it holds,
//! through shared borrows, and it returns the tick's [`ZonePart`].
//!
//! - ONE-CLASSIFICATION: a shard's serving class derives from the survey's `ShardState` and the owner's accepted
//!   entry at the shard record's tenure; the builder adds no second state table. The survey's state decides first,
//!   through the one state the survey's ONE-STATE order gives the shard: an unread shard is `Silent`; a record at
//!   `E = 0` is `Fresh`; a retirement request, an impaired volume, an unconfirmed loss or a replacement in progress
//!   with `Blocker::NoEligibleHost` is `Blocked`; any other replacement
//!   in progress, held or exhausted is `Cold`. Then a lost owner reads `Fresh`; then, while the owner's report is fresh,
//!   a held restart's diagnostic entry in that report (`observe::held_entry`) is `Blocked`, whatever verdict short of
//!   lost the owner has, and otherwise its entry decides: held or parked, a held tenure, or an unloadable metadata
//!   outcome is `Blocked`; a serving entry with no `refusal` is `Served`; withdrawn, closed or closing is
//!   `Withdrawn`; every other entry is `Recovering`. Every other shard reads `Silent`.
//! - SERVED-ADMITS-READS: a shard counts as `Served` only where its owner's entry reads serving and its
//!   [`VolumeEntry::refusal`] is `None`. A serving entry that carries a refusal reads `Blocked` under the held,
//!   parked and unloadable rules and `Recovering` otherwise, so its shard takes an exception row.
//!   The class of a serving entry is the same for both values of [`VolumeEntry::withheld`].
//! - STALE-SERVING: an entry of a fresh report, one whose last advance lies within the fresh window, that reads
//!   serving for a shard at a tenure below the shard record's `(g, 2E)` is stale once per host and shard, and counts
//!   once it has been observed stale for longer than the fresh window, so a predecessor's last report from before a
//!   takeover or a restart ages out before it counts. The time observed ends at the last tick whose fresh report of
//!   the host showed the claim. A counted claim keeps its count and its observed time on each tick that holds the
//!   host's report past the fresh window while the host's verdict reads live, unknown or conflict.
//! - Every shard outside the served class takes an exception row, and so does a served shard whose standby is past
//!   its target, so an operator can name each shard with no standby ([`ExceptionRow::admits`]).
//! - LOST-CARRIED: the [`Memory`] keeps, per shard, the active volume whose judgement last read lost. While the
//!   shard's records name the kept volume active, it counts as lost on a tick whose volume listing failed and left
//!   its health unjudged, and on a tick whose complete listing shows it in state `error` with an impaired or
//!   unjudged health. Each tick that counts the volume lost keeps the entry, and every other tick that reads the
//!   shard drops it. A tick that cannot read the shard keeps the entry while its volume listing failed or shows
//!   the kept volume in state `error`. A complete listing that omits the volume or lists it in another state
//!   clears the entry.
//! - UNFENCED-LOST: a read shard of class `Fresh` or `Blocked`, but for one whose row reads `Replacing`, which the
//!   blocked class holds where no listed disk fits, counts in [`ZonePart::owners_lost_unfenced`] where the tick's
//!   verdict reads the record's owner lost and the record stands at `E = 0`, or at the `(g, owner, E)` of an
//!   unfenced read of the shard's coverage page 0, which the caller reports through [`Builder::page_zero`]. Such a
//!   shard counts in
//!   [`ZonePart::owners_lost_unfenced_replaced`] too where its active volume's record names the shard and its
//!   receipt reads created for the record's generation and names the active volume.
//! - The [`Memory`] keeps, per shard with an exception row, the loop time it was first observed in its class (for a
//!   served shard, served and past its target), per stale host and shard the loop time it was first observed
//!   stale, and per shard of ENROLLING-PAST the loop time its run began, and drops every entry the tick left out but
//!   those of a shard the tick could not read. An exception row's age, the stale age and the age of an enrollment
//!   count from those times. The builder of the next tick is their one reader.
//! - The [`Memory`] also keeps, per stale host and shard, the loop time of the last tick whose fresh report showed
//!   its claim. The stale age ends at that time.
//! - BLOCKED-RUN: the [`Memory`] keeps one run per blocked shard. A run begins at the first tick that reads the
//!   shard in class `Blocked` and goes on through each later tick that reads it in another class than `Served` or
//!   cannot read it. A served reading ends the run. Where the survey's state fixed the class of the run's last
//!   blocked reading, a served reading ends it only on a tick whose volume listing is whole: a failed listing
//!   leaves an impaired volume's health unjudged, and the shard then reads by its owner's entry. A tick that leaves
//!   the shard out ends the run. [`ZonePart::blocked_oldest_us`] is taken over every run the tick keeps, ahead of
//!   the cut of the exception rows.

use std::collections::{BTreeMap, BTreeSet};

use super::MAX_ROWS;
use super::events::{at, count_one};
use super::part::{
    ALARMS, Alarmed, Budgets, CLASSES, Class, Events, ExceptionRow, Flags, GENERATION_MAX,
    HoldAlarm, LSN_END_MAX, RECEIPTS, ReceiptCount, STANDBYS, Standby, StoreState, ZonePart,
    closed_at, health_at, need_at, verdict_at,
};
use crate::failover::assignment::hmac;
use crate::failover::bounds::Bounds;
use crate::failover::loss::{Health, Phase as ReceiptPhase, tick_judges};
use crate::failover::reconcile;
use crate::failover::records::{
    ATTEMPTS_MAX, EventKind, Host, Reach, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::report::{
    Hold, HostReport, MAX_LEN as MAX_REPORT, Members, Metadata, Phase, ReportError, VolumeEntry,
};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::standbys::{self, Zone};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::{HostView, ShardRecords, held_entry};
use crate::failover::zone_loop::plan::{attempt_serves, need_of};
use crate::failover::zone_loop::status::{
    Blocker, EnrollPhase, ShardState, ShardStatus, ZoneStatus,
};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::storage::checkpoint::suffix_start;
use crate::storage::store::{Alarm, Tally};

/// A tenure `(g, 2E)`.
type Tenure = (ShardGeneration, ActivatedEpoch);

/// UNFENCED-LOST: the coverage page 0 reads of the loop's last actuation.
#[derive(Debug, Clone, Default)]
pub struct PageReads {
    /// Each shard's `(g, owner, E)` from the attach record step's latest `Readiness::Unfenced` result.
    pub unfenced: BTreeMap<Shard, Target>,
    /// True when the actuation's survey read no whole volume listing, or its attach record step waited
    /// `Reason::Unlisted`.
    pub unlisted: bool,
    /// True when `Reconciler::standby_ready` returned a store error to the attach record step.
    pub unread: bool,
}

/// One stale claim: the lower tenure a host's fresh report claims serving at, the loop time the claim was first
/// observed stale, and the loop time of the last tick whose fresh report of the host showed it.
#[derive(Debug, Clone, Copy)]
struct Claim {
    held: Tenure,
    since: u64,
    seen: u64,
}

/// BLOCKED-RUN: the loop time a shard's blocked run began, and whether the survey's state, rather than the owner's
/// report, fixed the class of its last blocked reading.
#[derive(Debug, Clone, Copy)]
struct BlockedRun {
    since: u64,
    surveyed: bool,
}

/// What the loop keeps across ticks for its zone part.
#[derive(Debug, Clone, Default)]
pub struct Memory {
    /// The loop's event counts since it started.
    pub events: Events,
    /// Per host, the digest of the last report the loop refused from it since [`Memory::forget`] last dropped the
    /// host's digest, so a run of equal refused reports counts once.
    refused: BTreeMap<Host, [u8; 32]>,
    since: BTreeMap<Shard, (Class, u64)>,
    /// Per shard the last tick could not read, the class and first-observed time it held when last read.
    held: BTreeMap<Shard, (Class, u64)>,
    stale: BTreeMap<(Shard, Host), Claim>,
    /// Per shard the last tick read `enrolling` with its exposure clock open, or could not read while it held such a
    /// run, the loop time the builder first read it so in that unbroken run (ENROLLING-PAST): ascending by shard,
    /// one entry a shard.
    enrolling: Vec<(Shard, u64)>,
    /// The run list the last tick replaced. The next builder empties it and fills it with its own runs, so a tick
    /// whose runs fit the list's capacity allocates nothing for them.
    spare: Vec<(Shard, u64)>,
    /// BLOCKED-RUN: per shard, its standing blocked run.
    blocked: BTreeMap<Shard, BlockedRun>,
    /// LOST-CARRIED: per shard, the active volume whose judgement last read lost.
    lost: BTreeMap<Shard, VolumeId>,
    /// EXHAUSTED-CARRIED: the shards the last tick counted under `Blocker::ReplacementExhausted`. A shard with an
    /// entry in `lost` holds its count by that volume; any other holds it by the evidence of its tenure.
    exhausted: BTreeSet<Shard>,
    /// For each alarm reason, `standing` records each shard's last alarmed tick and the time of its last counted
    /// alarm beginning.
    standing: [BTreeMap<Shard, Stood>; ALARMS.len()],
}

impl Memory {
    pub(crate) fn keeps_exhausted(&self, shard: Shard, judged: bool) -> bool {
        !judged && self.exhausted.contains(&shard) && !self.lost.contains_key(&shard)
    }

    /// When `judged` is false, the tick preserves the alarm count and any standing alarm.
    pub(crate) fn alarmed(
        &mut self,
        (reason, shard): (Alarmed, Shard),
        (tick, now_us): (u64, u64),
        judged: bool,
    ) {
        if judged {
            self.events.alarmed(reason);
        }
        let standing = &mut self.standing[at(ALARMS, reason)];
        let stood = standing.get(&shard).filter(|stood| stood.stands(tick));
        let due = |stood: &&Stood| judged && now_us.saturating_sub(stood.risen_us) >= STANDING_US;
        let kept = stood
            .filter(|stood| !due(stood))
            .map(|stood| stood.risen_us);
        if kept.is_none() {
            self.events.began(reason);
        }
        let risen_us = kept.unwrap_or(now_us);
        standing.insert(shard, Stood { tick, risen_us });
    }

    /// Counts a report the loop refused from `host` with `error` once per run of equal refused reports: a refused
    /// report whose digest equals the one the memory holds for the host counts nothing, and [`Memory::forget`] ends
    /// the run. The digest covers the length and every
    /// byte of a delivery of at most the report's `MAX_LEN`, and the length and first `MAX_LEN` bytes of a longer
    /// one, which the reader refuses by its length alone.
    pub(crate) fn refused(&mut self, host: Host, bytes: &[u8], error: ReportError) {
        let length = (bytes.len() as u64).to_be_bytes();
        let held = &bytes[..bytes.len().min(MAX_REPORT)];
        let digest = hmac(&[0; 32], &[REFUSED_DIGEST, &length, held]);
        if self.refused.insert(host, digest) != Some(digest) {
            self.events.refused(error);
        }
    }

    /// Drops the refused digest of `host`, so the host's next refused report counts. The zone loop drops it when it
    /// accepts the host's report, when it reads a repeat of the last report it accepted from the host, and when it
    /// admits a directory that changes the host's report key.
    pub(crate) fn forget(&mut self, host: Host) {
        self.refused.remove(&host);
    }

    /// Keeps the refused digests of the hosts `zone`, ascending, lists only. No directory the loop admits today
    /// reaches the drop, because [`Directory::succeeds`] refuses a directory that drops or rezones a listed host; the
    /// loop calls this on every tick all the same, so the map's bound of one digest per listed host holds without
    /// that rule.
    ///
    /// [`Directory::succeeds`]: crate::failover::zone_loop::directory::Directory::succeeds
    pub(crate) fn track(&mut self, zone: &[Host]) {
        self.refused
            .retain(|host, _| zone.binary_search(host).is_ok());
    }
}

/// An alarm begins again only after 30 consecutive ticks without it.
pub const CLEAR_TICKS: u64 = 30;
/// A standing alarm qualifies for another counted beginning one hour after its last counted beginning.
pub const STANDING_US: u64 = 3_600_000_000;

#[derive(Debug, Clone, Copy)]
struct Stood {
    tick: u64,
    risen_us: u64,
}

impl Stood {
    fn stands(&self, tick: u64) -> bool {
        tick.saturating_sub(self.tick) <= CLEAR_TICKS
    }
}

/// The domain of a refused report's digest.
const REFUSED_DIGEST: &[u8] = b"ebs-refused-report";

/// The loop's clock on the tick: the loop time, the zone's fresh window and the zone loop's `attach_stuck_us`, the
/// time past which an unbroken enrollment counts in [`ZonePart::enrolling_past`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub now_us: u64,
    pub fresh_us: u64,
    pub stuck_us: u64,
}

/// One host of the zone as the builder reads it: its verdict and, when its last report advance is within the fresh
/// window, that report.
#[derive(Debug, Clone, Copy)]
struct Seen<'a> {
    verdict: HostEvidence,
    fresh: Option<&'a HostReport>,
}

/// Builds one tick's [`ZonePart`] of one zone.
pub struct Builder<'a> {
    part: ZonePart,
    memory: &'a mut Memory,
    bounds: &'a Bounds,
    clock: Clock,
    hosts: BTreeMap<Host, Seen<'a>>,
    /// Per shard, the hosts whose fresh report holds an entry that reads serving, with the entry's tenure.
    serving: BTreeMap<Shard, Vec<(Host, Tenure)>>,
    since: BTreeMap<Shard, (Class, u64)>,
    held: BTreeMap<Shard, (Class, u64)>,
    stale: BTreeMap<(Shard, Host), Claim>,
    /// The stale claims [`Builder::carry_stale`] keeps for the shards the tick could not read. [`Builder::finish`]
    /// includes them in the same dwell calculation as the stale claims of the shards the tick read.
    unread_stale: BTreeMap<(Shard, Host), Claim>,
    /// Per shard of this tick's ENROLLING-PAST runs, the loop time its run began: ascending by shard, one entry a
    /// shard, as [`Memory`] keeps it.
    enrolling: Vec<(Shard, u64)>,
    /// The runs the tick keeps. They replace [`Memory::blocked`] at the end of the tick.
    blocked: BTreeMap<Shard, BlockedRun>,
    /// These entries replace [`Memory::lost`] at the end of the tick.
    lost: BTreeMap<Shard, VolumeId>,
    /// These shards replace [`Memory::exhausted`] at the end of the tick.
    exhausted: BTreeSet<Shard>,
    errored: BTreeSet<VolumeId>,
    /// UNFENCED-LOST: per shard, the `(g, owner, E)` of an unfenced read of its coverage page 0, as the caller
    /// reports it through [`Builder::page_zero`].
    page_zero: BTreeMap<Shard, Target>,
    unlisted: bool,
    unread: bool,
    uncounted: bool,
    rows: Vec<ExceptionRow>,
    /// The highest attempt counter, generation and next LSN over the shard records read, `None` before the first.
    highest: Option<Highest>,
    /// Recorded pairs and the pair caps summed over the active volumes.
    pairs_used: u64,
    pairs_limit: u64,
}

/// `Highest` tracks the maximum attempt counter, generation, and next LSN across the shard records a tick reads.
/// Each field takes its maximum independently, so the three values can come from three records.
#[derive(Debug, Clone, Copy)]
struct Highest {
    attempts: u64,
    generation: u64,
    lsn: u64,
}

/// The tenure `(g, 2E)` of `record`, `None` past the activated epochs.
fn tenure(record: &ShardRecord) -> Option<Tenure> {
    let epoch = ActivatedEpoch::new(record.attempts.checked_mul(2)?)?;
    Some((record.generation, epoch))
}

/// The class the owner's accepted entry gives its shard (SERVED-ADMITS-READS).
fn entry_class(entry: &VolumeEntry) -> Class {
    if matches!(entry.phase, Some(Phase::Held | Phase::Parked))
        || entry.hold == Some(Hold::Held)
        || entry.metadata == Some(Metadata::Unloadable)
    {
        return Class::Blocked;
    }
    match (entry.serving, entry.phase) {
        (Some(State::Serving), _) | (None, Some(Phase::Serving)) if entry.refusal.is_none() => {
            Class::Served
        }
        (Some(State::Withdrawn | State::Closed), _)
        | (None, Some(Phase::Withdrawn | Phase::Closing)) => Class::Withdrawn,
        _ => Class::Recovering,
    }
}

pub(crate) fn serves(entry: &VolumeEntry) -> bool {
    let serving = entry.serving == Some(State::Serving);
    serving && !entry.withheld && entry_class(entry) == Class::Served
}

/// The standby state of `status`, first match: `Unneeded` for a record at `E = 0`, a record of `Instance` or
/// `Attached` reach or an `Initial` shard; `Unknown`
/// for an unread shard or the survey's `StandbyUnknown`; `Enrolling` for an enrollment past its reservation, or one
/// in phase `Unreserved` whose reservation the tick's plan admitted (`reserved`); `Unknown` for a named standby
/// that holds a live attach of the active volume while `verdict` reads its host unknown or in conflict and the plan's
/// `need_of` gives the shard no need, whatever earlier survey state the shard takes; then `Named` with no exposure,
/// `Past` when overdue and `Within` otherwise. A named standby whose live attach holds no enrolled pair leaves the
/// shard a need, so its shard reads by its exposure.
/// `verdict` gives the tick's host verdicts, a host the tick did not feed reading unknown, as the planner reads them.
fn standby(
    status: &ShardStatus,
    records: Option<&ShardRecords>,
    reserved: bool,
    verdict: impl Fn(Host) -> HostEvidence,
) -> Standby {
    let takes_none =
        |held: &ShardRecords| held.record.attempts == 0 || held.record.reach != Reach::Shared;
    if records.is_some_and(takes_none) {
        return Standby::Unneeded;
    }
    let unjudged = records.is_some_and(|held| {
        let lost = |host| verdict(host) == HostEvidence::Lost;
        let named = held.record.standby.map(&verdict);
        matches!(named, Some(HostEvidence::Unknown | HostEvidence::Conflict))
            && need_of(held, lost).is_none()
    });
    match status.state {
        ShardState::Initial => Standby::Unneeded,
        ShardState::Unobserved(_) | ShardState::StandbyUnknown => Standby::Unknown,
        ShardState::Enrolling { phase, .. } if phase != EnrollPhase::Unreserved || reserved => {
            Standby::Enrolling
        }
        _ if unjudged => Standby::Unknown,
        _ if status.exposure_us.is_none() => Standby::Named,
        _ if status.overdue => Standby::Past,
        _ => Standby::Within,
    }
}

/// UNFENCED-LOST counts the active volume as a replacement when its record names the shard and a created receipt
/// for the shard record's generation names the active volume.
fn replaced(records: &ShardRecords) -> bool {
    reconcile::replaced(&records.record, &records.active, records.receipt.as_ref())
}

impl<'a> Builder<'a> {
    /// A builder of `zone`'s part for tick `zone_status.tick` on `clock`, with the survey's zone-wide status, every
    /// host of the zone beside whether its last report advance is older than the fresh window or absent (`silent`),
    /// the store client's `alarm` and `tally`, and the owner's `bounds`, which give the pair cap.
    pub fn new(
        (zone, zone_status): (Zone, &ZoneStatus),
        hosts: impl IntoIterator<Item = (&'a HostView, bool)>,
        memory: &'a mut Memory,
        bounds: &'a Bounds,
        store: (Alarm, &Tally),
        clock: Clock,
    ) -> Self {
        let (complete, holds) = (zone_status.complete, zone_status.holds);
        let flags = Flags {
            reports: complete.reports,
            instances: complete.instances,
            volumes: complete.volumes,
            store: complete.store,
            warm_up: holds.warm_up,
            zone_host: holds.zone_host,
            operator: holds.operator,
            cap_below: zone_status.cap_below.is_some(),
        };
        let census = match zone_status.census {
            Some(len) => Members::Known {
                used: len as u64,
                limit: zone_status.cap.min(standbys::MAX_SLOTS) as u64,
            },
            None => Members::Unavailable,
        };
        let mut counts = [0; super::part::VERDICTS];
        if let Some(verdicts) = &zone_status.verdicts {
            for (verdict, count) in [
                (HostEvidence::Live, verdicts.live),
                (HostEvidence::Lost, verdicts.lost),
                (HostEvidence::Conflict, verdicts.conflict),
                (HostEvidence::Unknown, verdicts.unknown),
            ] {
                counts[verdict_at(verdict)] = u32::try_from(count).unwrap_or(u32::MAX);
            }
        }
        let mut part = ZonePart {
            tick: zone_status.tick,
            flags,
            census,
            store: StoreState::of(store.0, store.1),
            ..ZonePart::blank(zone)
        };
        part.hosts.verdicts = counts;
        part.unnamed_volumes = zone_status.unnamed.map(u64::from);
        part.volumes[health_at(None)] = zone_status.unjudged;
        if let Some(gate) = &zone_status.gate {
            (part.gate_state, part.gate_reason) = (Some(gate.state), gate.reason);
            if gate.hold_alarm {
                part.gate_hold_alarm = HoldAlarm::Raised;
            }
        }
        let mut enrolling = std::mem::take(&mut memory.spare);
        enrolling.clear();
        let mut builder = Self {
            part,
            memory,
            bounds,
            clock,
            hosts: BTreeMap::new(),
            serving: BTreeMap::new(),
            since: BTreeMap::new(),
            held: BTreeMap::new(),
            stale: BTreeMap::new(),
            unread_stale: BTreeMap::new(),
            enrolling,
            blocked: BTreeMap::new(),
            lost: BTreeMap::new(),
            exhausted: BTreeSet::new(),
            errored: BTreeSet::new(),
            page_zero: BTreeMap::new(),
            unlisted: false,
            unread: false,
            uncounted: false,
            rows: Vec::new(),
            highest: None,
            pairs_used: 0,
            pairs_limit: 0,
        };
        for (view, silent) in hosts {
            builder.host(view, silent);
        }
        builder
    }

    /// `errored` takes the volumes the tick's complete listing shows in state `error`. LOST-CARRIED counts a kept
    /// volume as lost on a complete listing only when the volume is among them.
    pub fn errored(&mut self, volumes: impl IntoIterator<Item = VolumeId>) {
        self.errored = volumes.into_iter().collect();
    }

    /// `page_zero` receives, per shard, the `(g, owner, E)` under which a read of the shard's coverage page 0 found
    /// the page unfenced: a zero fence, or the fence of a session of an earlier generation. The caller asserts that
    /// reading for each target in `readings`. At `E > 0`, UNFENCED-LOST counts a shard only at a matching target.
    pub fn page_zero(&mut self, readings: PageReads) {
        (self.page_zero, self.unlisted, self.unread) =
            (readings.unfenced, readings.unlisted, readings.unread);
    }

    /// One host of the zone: a host the directory does not retire counts in the silent gauge's population, and a
    /// host whose report is fresh adds its self-suspicion and its serving entries. A host fed twice keeps its
    /// first view.
    fn host(&mut self, view: &'a HostView, silent: bool) {
        let host = view.entry.host;
        if self.hosts.contains_key(&host) {
            return;
        }
        let hosts = &mut self.part.hosts;
        if view.entry.state != DirectoryState::Retired {
            let (used, limit) = match hosts.silent {
                Members::Known { used, limit } => (used, limit),
                Members::Unavailable => (0, 0),
            };
            hosts.silent = Members::Known {
                used: used + u64::from(silent),
                limit: limit + 1,
            };
        }
        let fresh = view.report.as_deref().filter(|_| !silent);
        if let Some(report) = fresh {
            if report
                .host
                .detector
                .self_suspect_us
                .is_some_and(|left| left > 0)
            {
                count_one(&mut hosts.self_suspect);
            }
            for entry in &report.entries {
                if entry.serving == Some(State::Serving)
                    && let Some(held) = entry.tenure
                {
                    self.serving
                        .entry(entry.shard)
                        .or_default()
                        .push((host, held));
                }
            }
        }
        self.hosts.insert(
            host,
            Seen {
                verdict: view.verdict,
                fresh,
            },
        );
    }

    fn verdict(&self, host: Host) -> HostEvidence {
        self.hosts
            .get(&host)
            .map_or(HostEvidence::Unknown, |seen| seen.verdict)
    }

    /// One shard: the survey's `status` row, for a shard the tick read its `records`, and whether the tick's plan
    /// admitted a census reservation for it (`reserved`). Returns the class it counted for the shard into the part's
    /// `classes`: the class a caller names for the row.
    pub fn shard(
        &mut self,
        status: &ShardStatus,
        records: Option<&ShardRecords>,
        reserved: bool,
    ) -> Class {
        let class = self.class(status, records);
        count_one(&mut self.part.classes[at(CLASSES, class)]);
        let standby = standby(status, records, reserved, |host| self.verdict(host));
        if standby != Standby::Unneeded {
            count_one(&mut self.part.standby[at(STANDBYS, standby)]);
        }
        if let Some(blocker) = status.blocker {
            count_one(&mut self.part.blockers[blocker.position()]);
        }
        if let Some(unserved) = status.unserved.filter(|unserved| unserved.past) {
            let at = (self.part.tick, self.clock.now_us);
            (self.memory).alarmed((Alarmed::Unserved, status.shard), at, unserved.judged);
        }
        if status.moved.is_some() {
            count_one(&mut self.part.moved_unserved);
        }
        let unread = matches!(status.state, ShardState::Unobserved(_));
        let exposed = standby == Standby::Enrolling && status.exposure_us.is_some();
        self.enrollment(status.shard, exposed, unread);
        self.blocked_run(status, class);
        let excepted = ExceptionRow::admits(class, standby);
        let since = self.first_observed(status.shard, class, excepted, unread);
        if unread {
            self.carry_stale(status.shard);
        }
        if excepted {
            self.rows.push(ExceptionRow {
                shard: status.shard,
                class,
                standby,
                age_us: self.clock.now_us.saturating_sub(since),
            });
        }
        let Some(records) = records else {
            let kept = (self.memory.lost.get(&status.shard).copied())
                .filter(|volume| !self.part.flags.volumes || self.errored.contains(volume));
            if let Some(volume) = kept {
                self.lost.insert(status.shard, volume);
                count_one(&mut self.part.volumes[health_at(Some(Health::Lost))]);
            }
            self.exhausted(status, None, kept.map(|volume| (volume, false)));
            return class;
        };
        let record = &records.record;
        let lost = |host| self.verdict(host) == HostEvidence::Lost;
        let replacing = matches!(status.state, ShardState::Replacing { .. });
        let lost_owner =
            matches!(class, Class::Fresh | Class::Blocked) && !replacing && lost(record.owner);
        let unfenced = lost_owner && self.unfenced(status.shard, record);
        if let Some(need) = need_of(records, lost).filter(|_| !attempt_serves(records)) {
            count_one(&mut self.part.needs[need_at(need)]);
        }
        self.uncounted |= lost_owner && !unfenced;
        if unfenced {
            count_one(&mut self.part.owners_lost_unfenced);
            if replaced(records) {
                count_one(&mut self.part.owners_lost_unfenced_replaced);
            }
        }
        if let Some(receipt) = records.receipt.as_ref()
            && receipt.request.generation > record.generation
        {
            let counted = match (receipt.held, receipt.phase) {
                (true, _) => ReceiptCount::Held,
                (false, ReceiptPhase::Open) => ReceiptCount::Open,
                (false, ReceiptPhase::Issued) => ReceiptCount::Issued,
                (false, ReceiptPhase::Created(_)) => ReceiptCount::Created,
            };
            count_one(&mut self.part.receipts[at(RECEIPTS, counted)]);
        }
        let health = self.carried(status.shard, records);
        count_one(&mut self.part.volumes[health_at(health)]);
        let lost = (health == Some(Health::Lost)).then(|| {
            let judged = records.judgement.health == Some(Health::Lost);
            (record.active, judged && self.serves(status.shard, record))
        });
        self.exhausted(status, Some(records), lost);
        self.attaches(&records.active);
        if records.active.volume == record.active && records.active.ended(record.owner) {
            count_one(&mut self.part.owners_ended);
        }
        if status.state == ShardState::Closed
            && let Some(closed) = status.closed
        {
            count_one(&mut self.part.attaches.closed[closed_at(closed)]);
        }
        let read = Highest {
            attempts: u64::from(record.attempts),
            generation: record.generation.get(),
            lsn: suffix_start(record),
        };
        self.highest = Some(self.highest.map_or(read, |held| Highest {
            attempts: held.attempts.max(read.attempts),
            generation: held.generation.max(read.generation),
            lsn: held.lsn.max(read.lsn),
        }));
        self.stale(record);
        class
    }

    fn unfenced(&self, shard: Shard, record: &ShardRecord) -> bool {
        record.attempts == 0 || self.page_zero.get(&shard) == Some(&Target::of(record))
    }

    /// LOST-CARRIED for one read shard: the health its active volume counts under on this tick.
    fn carried(&mut self, shard: Shard, records: &ShardRecords) -> Option<Health> {
        let read = records.judgement.health;
        let volume = records.record.active;
        let kept = self.memory.lost.get(&shard) == Some(&volume);
        let listed = self.part.flags.volumes;
        let errored = self.errored.contains(&volume);
        let lost = match read {
            Some(Health::Lost) => true,
            None if !listed => kept,
            None | Some(Health::Impaired) if listed && errored => kept,
            _ => false,
        };
        if !lost {
            return read;
        }
        self.lost.insert(shard, volume);
        Some(Health::Lost)
    }

    fn exhausted(
        &mut self,
        status: &ShardStatus,
        records: Option<&ShardRecords>,
        lost: Option<(VolumeId, bool)>,
    ) {
        let shard = status.shard;
        let read = status.blocker == Some(Blocker::ReplacementExhausted);
        let unread = matches!(status.state, ShardState::Unobserved(_));
        let stands = match (self.memory.lost.get(&shard), lost) {
            (Some(kept), Some((volume, served))) => {
                *kept == volume && !(served && status.state == ShardState::Protected)
            }
            (Some(_), None) => false,
            (None, _) => {
                let listed = (self.part.flags.instances, self.part.flags.volumes);
                let judged = match records {
                    Some(held) => tick_judges(held, Some(self.verdict(held.record.owner)), listed),
                    None => listed.0,
                };
                self.memory.keeps_exhausted(shard, !unread && judged)
            }
        };
        let kept =
            stands && self.memory.exhausted.contains(&shard) && !status.state.retires_or_replaces();
        if kept && !read {
            count_one(&mut self.part.blockers[Blocker::ReplacementExhausted.position()]);
        }
        if kept || read {
            self.exhausted.insert(shard);
        }
    }

    /// `serves` requires a serving claim for `shard` in [`Builder::serving`] that matches both `record.owner` and
    /// the record's tenure.
    fn serves(&self, shard: Shard, record: &ShardRecord) -> bool {
        let claims = self.serving.get(&shard).map_or(&[][..], Vec::as_slice);
        tenure(record).is_some_and(|held| claims.contains(&(record.owner, held)))
    }

    /// ENROLLING-PAST for one shard. A shard that reads `enrolling` with its exposure clock open (`exposed`) keeps the
    /// time its run began, or starts a run now, and counts once the run is older than the stuck bound. A shard the
    /// tick could not read (`unread`) keeps its run for a later tick; any other reading ends the run. The tick's runs
    /// stay ascending by shard with one entry a shard: a shard above the last run is appended, as every shard is on a
    /// tick that feeds its shards in ascending order, and any other takes its place by search. A shard fed twice
    /// keeps its one entry, since each of its kept readings gives the same time.
    fn enrollment(&mut self, shard: Shard, exposed: bool, unread: bool) {
        let now_us = self.clock.now_us;
        let by_shard = |&(held, _): &(Shard, u64)| held;
        let runs = &self.memory.enrolling;
        let run = runs.binary_search_by_key(&shard, by_shard).ok();
        let kept = run.map(|at| runs[at].1).filter(|_| exposed || unread);
        let Some(since) = kept.or(exposed.then_some(now_us)) else {
            return;
        };
        if (self.enrolling.last()).is_none_or(|&(last, _)| last < shard) {
            self.enrolling.push((shard, since));
        } else if let Err(at) = self.enrolling.binary_search_by_key(&shard, by_shard) {
            self.enrolling.insert(at, (shard, since));
        }
        if exposed && now_us.saturating_sub(since) > self.clock.stuck_us {
            count_one(&mut self.part.enrolling_past);
        }
    }

    /// BLOCKED-RUN for one shard that the tick counts in `class`. An unread shard counts as `Silent`, so its run goes
    /// on.
    fn blocked_run(&mut self, status: &ShardStatus, class: Class) {
        let kept = self.memory.blocked.get(&status.shard).copied();
        let run = match class {
            Class::Blocked => Some(BlockedRun {
                since: kept.map_or(self.clock.now_us, |run| run.since),
                surveyed: status.state.class().is_some(),
            }),
            Class::Served => kept.filter(|run| run.surveyed && !self.part.flags.volumes),
            _ => kept,
        };
        if let Some(run) = run {
            self.blocked.insert(status.shard, run);
        }
    }

    /// The loop time `shard` was first observed in `class`, recorded for the next tick when the shard takes an
    /// exception row (`excepted`). A class the memory holds for the shard, from the last tick or from the last tick
    /// that read it, keeps its time; any other starts now. On a tick that could not read the shard (`unread`), the
    /// class it held when last read is parked, so its age resumes when a later tick reads it in that class; `held`
    /// gains an entry only on such a tick.
    fn first_observed(&mut self, shard: Shard, class: Class, excepted: bool, unread: bool) -> u64 {
        let last = self.memory.since.get(&shard).copied();
        let parked = self.memory.held.get(&shard).copied();
        if unread && let Some(prior) = last.filter(|(was, _)| *was != class).or(parked) {
            self.held.insert(shard, prior);
        }
        let since = [last, parked]
            .into_iter()
            .flatten()
            .find(|(was, _)| *was == class)
            .map_or(self.clock.now_us, |(_, at)| at);
        if excepted {
            self.since.insert(shard, (class, since));
        }
        since
    }

    /// For an unread shard, the builder preserves a stale claim's original `since` when its host view is missing, a
    /// serving claim matches its host and tenure, or [`Builder::outlasts`] holds for it. A matching claim moves the
    /// claim's `seen` to this tick, and the other two preserve `seen`.
    fn carry_stale(&mut self, shard: Shard) {
        let (Some(first), Some(last)) = (Host::new(1), Host::new(u64::MAX)) else {
            return;
        };
        let claims = self.serving.get(&shard).map_or(&[][..], Vec::as_slice);
        let seen = self.clock.now_us;
        for (key, claim) in self.memory.stale.range((shard, first)..=(shard, last)) {
            if claims.contains(&(key.1, claim.held)) {
                self.unread_stale.insert(*key, Claim { seen, ..*claim });
            } else if !self.hosts.contains_key(&key.1) || self.outlasts(key.1, claim) {
                self.unread_stale.insert(*key, *claim);
            }
        }
    }

    /// `outlasts` is true for a counted `claim` of `host` on a tick that holds the host's report past the fresh
    /// window under a verdict of live, unknown or conflict.
    fn outlasts(&self, host: Host, claim: &Claim) -> bool {
        let counted = claim.seen.saturating_sub(claim.since) > self.clock.fresh_us;
        let quiet = |seen: &Seen| seen.fresh.is_none() && seen.verdict != HostEvidence::Lost;
        counted && self.hosts.get(&host).is_some_and(quiet)
    }

    /// Under ONE-CLASSIFICATION, a fixed survey class takes precedence. For a lost owner, the shard's class is
    /// `Blocked` where the row is `StandbyUnknown` with `LossUnconfirmed`, and `Fresh` otherwise. Then, while the owner's report is fresh, a held restart's diagnostic entry in it
    /// ([`held_entry`]) reads `Blocked` and otherwise the owner's entry at the record's tenure decides; every other
    /// shard reads `Silent`.
    fn class(&self, status: &ShardStatus, records: Option<&ShardRecords>) -> Class {
        let replacing = matches!(status.state, ShardState::Replacing { .. });
        if replacing && status.blocker == Some(Blocker::NoEligibleHost) {
            return Class::Blocked;
        }
        if let Some(class) = status.state.class() {
            return class;
        }
        let Some(records) = records else {
            return Class::Silent;
        };
        let owner = records.record.owner;
        let seen = self.hosts.get(&owner);
        if seen.is_some_and(|seen| seen.verdict == HostEvidence::Lost) {
            let stranded = (status.state, status.blocker)
                == (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
            return match stranded {
                true => Class::Blocked,
                false => Class::Fresh,
            };
        }
        let Some(report) = seen.and_then(|seen| seen.fresh) else {
            return Class::Silent;
        };
        if held_entry(&records.record, &report.entries).is_some() {
            return Class::Blocked;
        }
        let entry = records.entries.iter().find(|(host, _)| *host == owner);
        entry.map_or(Class::Silent, |(_, entry)| entry_class(entry))
    }

    fn attaches(&mut self, volume: &VolumeRecord) {
        let a = &mut self.part.attaches;
        a.live = a.live.saturating_add(volume.live_hosts().count() as u32);
        let ended = |seq| {
            volume
                .event(seq)
                .is_some_and(|event| event.kind == EventKind::Ended)
        };
        let pinned = volume.pairs.iter().filter(|held| ended(held.attach));
        a.ended_paired = a.ended_paired.saturating_add(pinned.count() as u32);
        for host in volume.hosts_with_attach_event() {
            match volume.latest_entry(host) {
                Some((seq, event)) if event.kind == EventKind::Ended => {
                    if volume.pinned(host, seq).is_none() {
                        count_one(&mut a.ended_unpaired);
                    }
                }
                Some((_, event)) if event.kind == EventKind::Gone => count_one(&mut a.gone),
                _ => {}
            }
        }
        self.pairs_used += volume.pairs.len() as u64;
        self.pairs_limit += self.bounds.pair_cap() as u64;
    }

    /// Records each host whose fresh report holds an entry that reads serving for `record`'s shard below its
    /// tenure (STALE-SERVING), once per host and shard, from the time the loop first observed that claimed tenure
    /// stale; a claim at another tenure starts now, and of several claims the oldest stands.
    fn stale(&mut self, record: &ShardRecord) {
        let Some(current) = tenure(record) else {
            return;
        };
        let entries = self
            .serving
            .get(&record.shard)
            .map_or(&[][..], Vec::as_slice);
        for &(host, held) in entries {
            if held >= current {
                continue;
            }
            let key = (record.shard, host);
            let kept = (self.memory.stale.get(&key)).filter(|claim| claim.held == held);
            let seen = self.clock.now_us;
            let since = kept.map_or(seen, |claim| claim.since);
            if self.stale.get(&key).is_none_or(|other| since < other.since) {
                self.stale.insert(key, Claim { held, since, seen });
            }
        }
        let (Some(first), Some(last)) = (Host::new(1), Host::new(u64::MAX)) else {
            return;
        };
        let kept = (self.memory.stale).range((record.shard, first)..=(record.shard, last));
        for (key, claim) in kept {
            if claim.held < current && self.outlasts(key.1, claim) {
                self.stale.entry(*key).or_insert(*claim);
            }
        }
    }

    /// The tick's part: the exception rows oldest first, then by shard, at most [`MAX_ROWS`] with the rest counted
    /// as omitted, the stale entries observed stale for longer than the fresh window, and the age of the oldest
    /// blocked run. The memory keeps this tick's first-observed times, those of the shards the tick could not read,
    /// and its blocked runs, and drops the rest.
    pub fn finish(mut self) -> ZonePart {
        let mut part = self.part;
        part.flags.volumes &= !(self.unlisted && self.uncounted);
        part.flags.store &= !(self.unread && self.uncounted);
        for standing in &mut self.memory.standing {
            standing.retain(|_, stood| stood.stands(part.tick));
        }
        part.events = self.memory.events;
        self.rows
            .sort_by_key(|row| (core::cmp::Reverse(row.age_us), row.shard));
        part.omitted = self.rows.len().saturating_sub(MAX_ROWS) as u32;
        self.rows.truncate(MAX_ROWS);
        part.rows = self.rows;
        self.stale.extend(self.unread_stale);
        let dwelled = (self.stale.values())
            .map(|claim| claim.seen.saturating_sub(claim.since))
            .filter(|&dwell| dwell > self.clock.fresh_us);
        let (count, oldest) = dwelled.fold((0u32, None), |(count, oldest), dwell| {
            (count.saturating_add(1), oldest.max(Some(dwell)))
        });
        part.stale_serving = count;
        part.stale_oldest_us = oldest;
        part.blocked_oldest_us = (self.blocked.values())
            .map(|run| self.clock.now_us.saturating_sub(run.since))
            .max();
        if self.pairs_limit > 0 {
            part.attaches.pairs = Members::Known {
                used: self.pairs_used,
                limit: self.pairs_limit,
            };
        }
        if let Some(Highest {
            attempts,
            generation,
            lsn,
        }) = self.highest
        {
            part.budgets = Budgets {
                attempts: Members::Known {
                    used: attempts,
                    limit: u64::from(ATTEMPTS_MAX),
                },
                generation: Members::Known {
                    used: generation.min(GENERATION_MAX),
                    limit: GENERATION_MAX,
                },
                lsn: Members::Known {
                    used: lsn.min(LSN_END_MAX),
                    limit: LSN_END_MAX,
                },
            };
        }
        self.memory.since = self.since;
        self.memory.held = self.held;
        self.memory.stale = self.stale;
        self.memory.blocked = self.blocked;
        self.memory.lost = self.lost;
        self.memory.exhausted = self.exhausted;
        self.memory.spare = std::mem::replace(&mut self.memory.enrolling, self.enrolling);
        part
    }
}

#[cfg(test)]
#[path = "../status_build_tests.rs"]
mod tests;
