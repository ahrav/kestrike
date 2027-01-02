//! The `Replace` step replaces a lost volume for a shard with `Instance` or `Attached` reach.
//!
//! - PROVED-LOSS: [`drive`] returns `Runs(receipt.phase)` for a matching, unheld receipt after checking for exhaustion
//!   and a newly latched hold.
//! - ATTEMPTS-BY-LIST: `abandon` retires the attempt's disk, so the directory's disk list bounds the attempts.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::attachments::InstanceId;
use crate::failover::flip::next_generation;
use crate::failover::loss::{
    CreateError, Decision, Evidence, Phase, Provider, Receipt, refused, single_reach, tick_judges,
};
use crate::failover::reconcile::{ReconcileError, StandbyGate, marks, misstated};
use crate::failover::records::{Host, Layout, MIN_ERA, Reach, VolumeId, VolumeRecord, VolumeState};
use crate::failover::report::status::AttachOutcome;
use crate::failover::retire::Target;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{Budget, Reason, Tick, Verdict};
use crate::failover::zone_loop::directory::{DirectoryState, DiskEntry};
use crate::failover::zone_loop::disks::{NoDisk, left_by_create};
use crate::failover::zone_loop::evidence::{
    HostEvidence, ListedVolumeState, VolumeCondition, VolumeStatus,
};
use crate::failover::zone_loop::observe::{ShardRecords, ShardView, ZoneView};
use crate::failover::zone_loop::plan::{Moves, created, pending, stated};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::sources::{ListedVolume, VolumeSource};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

pub(crate) type Picks = BTreeMap<Shard, Result<DiskEntry, NoDisk>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drive {
    Claim { held: bool },
    Held,
    Exhausted,
    Runs(Phase),
}

pub(crate) fn drive(view: &ZoneView, records: &ShardRecords) -> Option<Drive> {
    let record = &records.record;
    if record.reach == Reach::Shared {
        return None;
    }
    let receipt = pending(records);
    let marked = receipt.filter(|receipt| marks(receipt, record).is_ok());
    let held = receipt.is_some_and(|receipt| receipt.held);
    let latches = receipt.is_none_or(|receipt| !receipt.held && !receipt.released);
    let claim = match view.proved.get(&record.shard) {
        Some(Decision::Hold(None)) => return Some(Drive::Exhausted),
        Some(Decision::Hold(Some(_))) if latches => return Some(Drive::Claim { held: true }),
        Some(Decision::Hold(Some(_)) | Decision::Provision(_)) => Some(Drive::Claim { held }),
        Some(Decision::Retain) | None => None,
    };
    match marked {
        Some(_) if held => Some(Drive::Held),
        Some(receipt) => Some(Drive::Runs(receipt.phase)),
        None => claim,
    }
}

pub(super) fn row(
    view: &ZoneView,
    records: &ShardRecords,
) -> Option<(ShardState, Option<Blocker>)> {
    let phase = pending(records).map_or(Phase::Open, |receipt| receipt.phase);
    Some(match drive(view, records)? {
        Drive::Exhausted => (
            ShardState::ReplacementExhausted,
            Some(Blocker::ReplacementExhausted),
        ),
        Drive::Held | Drive::Claim { held: true } => {
            (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold))
        }
        Drive::Claim { held: false } | Drive::Runs(_) => (ShardState::Replacing { phase }, None),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Crossing {
    Attach((Host, u32), InstanceId),
    Supersede(Host),
    Abandon,
    Wait(Blocker),
    Unfit(NoDisk),
}

impl Crossing {
    pub(super) fn host(self) -> Option<Host> {
        match self {
            Self::Attach((host, _), _) | Self::Supersede(host) => Some(host),
            Self::Abandon | Self::Wait(_) | Self::Unfit(_) => None,
        }
    }

    pub(super) fn blocker(self) -> Option<Blocker> {
        match self {
            Self::Wait(blocker) => Some(blocker),
            Self::Unfit(none) => none.blocker(),
            Self::Attach(..) | Self::Supersede(_) | Self::Abandon => None,
        }
    }
}

pub(super) fn destined(view: &ZoneView, records: &ShardRecords) -> Option<Host> {
    let record = &records.record;
    let receipt = pending(records).filter(|receipt| marks(receipt, record).is_ok())?;
    let (phase, layout) = (receipt.phase, receipt.layout);
    let left = |disk: &DiskEntry| match view.disks.get(&disk.volume) {
        Some(Ok(Some(held))) => left_by_create(held, record.shard, layout),
        _ => false,
    };
    let own = |disk: &&DiskEntry| match phase {
        Phase::Open => false,
        Phase::Issued => left(disk),
        Phase::Created(volume) => disk.volume == volume,
    };
    let mut disks = view.directory.disks().iter();
    let disk = disks.find(|disk| disk.reach == record.reach && own(disk));
    disk.map(|disk| disk.host)
}

pub(super) fn unfit(view: &ZoneView, disk: &DiskEntry, instance: InstanceId) -> Option<NoDisk> {
    if disk.reach != Reach::Attached {
        return None;
    }
    let Some(rows) = view.volumes.as_ref().ok().filter(|_| !view.late_volumes) else {
        return Some(NoDisk::Unsurveyed);
    };
    // State and attachment say where a volume is, not whether it serves. A status word that the listing does not know
    // can say that it does not, so it refuses the disk as the state `error` does, and the pick goes on to the next.
    // `Failed` under such a word states no `error`: the word can go, and the wait ends with it.
    let fails = |row: &ListedVolume| {
        let VolumeCondition { state, status } = row.condition;
        row.volume == disk.volume
            && (state == ListedVolumeState::Error || status == VolumeStatus::UnknownWord)
    };
    if rows.iter().any(fails) {
        return Some(NoDisk::Failed(disk.volume));
    }
    let shown = view.listing(disk.volume).unwrap_or_default();
    let alone = matches!(shown, [listed] if listed == instance.as_str());
    (!alone).then_some(NoDisk::Elsewhere(disk.volume))
}

fn listed<'a>(
    view: &'a ZoneView,
    (reach, held): (Reach, &VolumeRecord),
    volume: VolumeId,
) -> Option<&'a DiskEntry> {
    let event = held.events.first();
    let mut disks = view.directory.disks().iter();
    disks.find(|disk| {
        (disk.volume, disk.reach) == (volume, reach)
            && event.is_none_or(|event| event.host == disk.host)
    })
}

fn omits(view: &ZoneView, records: &ShardRecords) -> Option<VolumeId> {
    let volume = pending(records)?.phase.volume()?;
    let held = created(records, volume)?;
    let listed = listed(view, (records.record.reach, held), volume);
    listed.is_none().then_some(volume)
}

pub(crate) fn crossing(
    view: &ZoneView,
    (records, volume): (&ShardRecords, VolumeId),
    moving: &Moves,
) -> Crossing {
    let Some(held) = created(records, volume) else {
        return Crossing::Wait(Blocker::StoreUnavailable);
    };
    let (record, disks) = (&records.record, view.directory.disks());
    let event = held.events.first();
    let disk = listed(view, (record.reach, held), volume);
    let bound = event.and_then(|event| event.instance);
    let ended = bound.is_some_and(|instance| view.terminated.contains(&instance));
    let named = event.map(|event| event.host).or(disk.map(|disk| disk.host));
    let host = (view.hosts.iter()).find(|host| Some(host.entry.host) == named);
    let verdict = host.map_or(HostEvidence::Unknown, |host| host.verdict);
    let lost = verdict == HostEvidence::Lost || (ended && record.reach == Reach::Instance);
    if held.state >= VolumeState::Retired || lost {
        return Crossing::Abandon;
    }
    let Some(disk) = disk else {
        return match disks.iter().any(|disk| disk.volume == record.active) {
            true if view.dropped.contains(&volume) => Crossing::Abandon,
            true => Crossing::Wait(Blocker::NoEligibleHost),
            false => Crossing::Unfit(NoDisk::Unlisted(volume)),
        };
    };
    if held.layout.check_created_on(disk.units).is_err() {
        return Crossing::Unfit(NoDisk::small(volume, held.layout, disk.units));
    }
    let drains = host.is_some_and(|host| host.entry.state == DirectoryState::Draining);
    if drains && disk.host != record.owner {
        return Crossing::Unfit(NoDisk::Draining(disk.host));
    }
    let Some(host) = host.filter(|_| verdict == HostEvidence::Live) else {
        return Crossing::Wait(Blocker::LossUnconfirmed);
    };
    let instance = host.entry.instance;
    if event.is_some() && bound != Some(instance) {
        return Crossing::Unfit(NoDisk::Rebound(disk.host));
    }
    if misstated(&stated(&view.hosts), disk.host, instance) || moving.holds(disk.host) {
        return Crossing::Wait(Blocker::OwnerNotReady);
    }
    match unfit(view, disk, instance) {
        Some(NoDisk::Unsurveyed) => return Crossing::Wait(Blocker::ControlPlaneUnavailable),
        Some(none) => return Crossing::Unfit(none),
        None => {}
    }
    match event {
        None => match host.report.as_ref().map(|report| report.host.build.era) {
            None => Crossing::Wait(Blocker::LossUnconfirmed),
            Some(era) if era < MIN_ERA => Crossing::Unfit(NoDisk::Era(disk.host)),
            Some(era) => Crossing::Attach((disk.host, era), instance),
        },
        Some(_) => Crossing::Supersede(disk.host),
    }
}

pub(super) struct Listed(pub(super) VolumeId);

impl Provider for Listed {
    fn create(&mut self, _token: &str, _layout: Layout) -> Result<VolumeId, CreateError> {
        Ok(self.0)
    }
}

type Stepped = (Verdict, Option<Replaced>);

fn read_of(shard: &ShardView) -> Option<&ShardRecords> {
    shard.records.as_ref().ok()?.as_ref()
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn prove(
        &mut self,
        view: &mut ZoneView,
        listed: bool,
        now_us: u64,
        sources: &mut impl VolumeSource,
    ) {
        let single = |records: &&ShardRecords| records.record.reach != Reach::Shared;
        for records in view.shards.iter().filter_map(read_of).filter(single) {
            let record = &records.record;
            let owner = view
                .hosts
                .iter()
                .find(|host| host.entry.host == record.owner);
            if owner.is_some_and(|host| host.report.is_some()) {
                let (shard, target) = (record.shard, Target::of(record));
                (self.survey.exposure).park(shard, target, refused(records), now_us);
            }
        }
        let instances = listed && !view.late_instances;
        let listed = (instances, view.volumes.is_ok() && !view.late_volumes);
        let proves = |records: &ShardRecords| {
            let record = &records.record;
            let Some(evidence) = self.judged(view, records, now_us) else {
                let mut hosts = view.hosts.iter().filter(|_| !view.late_instances);
                let owner = hosts.find(|host| host.entry.host == record.owner);
                let judged = tick_judges(records, owner.map(|host| host.verdict), listed);
                let kept = self.telemetry.keeps_exhausted(record.shard, judged)
                    && next_generation(record).is_none();
                return kept.then_some((record.shard, Decision::Hold(None)));
            };
            Some((record.shard, single_reach(record, &evidence)))
        };
        let held = view.shards.iter().filter_map(read_of).filter(single);
        view.proved = held.filter_map(proves).collect();
        let read = || view.shards.iter().filter_map(read_of);
        let out: BTreeSet<VolumeId> = (read().filter(single))
            .filter_map(|records| omits(view, records))
            .collect();
        self.omitted.retain(|volume, _| out.contains(volume));
        for volume in out {
            self.omitted.entry(volume).or_insert(self.ticks);
        }
        let earlier = |(&volume, &since): (&VolumeId, &u64)| (since < self.ticks).then_some(volume);
        view.dropped = self.omitted.iter().filter_map(earlier).collect();
        let picks = |records: &ShardRecords| {
            let issued = |receipt: &&Receipt| {
                receipt.phase == Phase::Issued && marks(receipt, &records.record).is_ok()
            };
            pending(records).filter(issued).is_some()
                || drive(view, records) == Some(Drive::Runs(Phase::Open))
        };
        let read = || view.shards.iter().filter_map(read_of);
        let actives: BTreeMap<Shard, VolumeId> = (read().filter(single))
            .map(|records| (records.record.shard, records.record.active))
            .collect();
        let fresh = read().any(picks);
        if view.census.is_ok() {
            self.sweep(view, actives, fresh, sources);
        }
    }

    pub(super) fn succeed(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        records: &ShardRecords,
        budget: &mut Budget<'_>,
    ) -> Stepped {
        let shard = records.record.shard;
        match (drive(tick.view, records), pending(records)) {
            (Some(Drive::Claim { held }), _) => {
                match self.judged(tick.view, records, tick.surveyed_us) {
                    Some(evidence) => self.claim(gate, (records, &evidence), held, budget),
                    None => (Verdict::Wait(Reason::Unconfirmed), None),
                }
            }
            (Some(Drive::Runs(phase)), Some(receipt)) => match (phase, tick.picks.get(&shard)) {
                (_, Some(Err(none))) => (Verdict::Wait(Reason::NoDisk(*none)), None),
                (Phase::Created(volume), _) => {
                    self.cross(gate, tick, (records, receipt, volume), budget)
                }
                (_, Some(Ok(disk))) => self.take(gate, receipt, disk.volume, budget),
                (_, None) => (Verdict::Wait(Reason::Moved), None),
            },
            (Some(Drive::Held), _) => (Verdict::Wait(Reason::Held), None),
            _ => (Verdict::Wait(Reason::Unconfirmed), None),
        }
    }

    fn claim(
        &mut self,
        gate: &StandbyGate,
        (records, evidence): (&ShardRecords, &Evidence),
        held: bool,
        budget: &mut Budget<'_>,
    ) -> Stepped {
        if !budget.spend_write() && !held {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let record = &records.record;
        let (verdict, decision) = match self.reconciler.claim(gate, record.shard, evidence) {
            Ok(Some(read)) => {
                let held = read.value();
                if held.held && matches!(held.phase, Phase::Created(_)) {
                    let kept = (held.request, held.attempt);
                    self.hold_barred.insert(record.shard, kept);
                }
                match (held.held, held.request) {
                    (true, made) => (Verdict::Wait(Reason::Held), Decision::Hold(Some(made))),
                    (false, made) => (Verdict::Advance, Decision::Provision(made)),
                }
            }
            Ok(None) => return (Verdict::Wait(Reason::Moved), None),
            Err(error) => return (self.failed(error), None),
        };
        self.telemetry.events.decided(decision);
        (verdict, Some(Replaced::Decided(decision)))
    }

    fn take(
        &mut self,
        gate: &StandbyGate,
        receipt: &Receipt,
        disk: VolumeId,
        budget: &mut Budget<'_>,
    ) -> Stepped {
        if !budget.spend_write() {
            return (Verdict::Wait(Reason::Budget), None);
        }
        let admitted = (receipt.request, receipt.attempt);
        let (made, wrote) = (self.reconciler).create_attempt(gate, admitted, 0, &mut Listed(disk));
        if !wrote {
            budget.return_write();
        }
        match made {
            Ok(_) => (Verdict::Advance, Some(Replaced::Created(Ok(())))),
            Err(error) => (self.failed(error), None),
        }
    }

    fn cross(
        &mut self,
        gate: &StandbyGate,
        tick: &Tick<'_>,
        (records, receipt, volume): (&ShardRecords, &Receipt, VolumeId),
        budget: &mut Budget<'_>,
    ) -> Stepped {
        let shard = records.record.shard;
        let next = crossing(tick.view, (records, volume), &self.moving());
        let crossed = match next {
            Crossing::Wait(blocker) => {
                let reason = match blocker {
                    Blocker::StoreUnavailable => Reason::NoDisk(NoDisk::Unread(volume)),
                    Blocker::NoEligibleHost => Reason::NoDisk(NoDisk::Unlisted(volume)),
                    Blocker::LossUnconfirmed => Reason::Unconfirmed,
                    Blocker::ControlPlaneUnavailable => Reason::Unlisted,
                    _ => Reason::Attacher,
                };
                return (Verdict::Wait(reason), None);
            }
            Crossing::Unfit(none) => return (Verdict::Wait(Reason::NoDisk(none)), None),
            Crossing::Attach(at, instance) => {
                if !budget.spend_write() {
                    return (Verdict::Wait(Reason::Budget), None);
                }
                let steps = &mut self.reconciler;
                let recorded = steps.record_attach_bound(shard, volume, at, instance);
                if recorded.is_ok() {
                    self.telemetry.events.attached(AttachOutcome::Recorded);
                }
                recorded.map(|_| Replaced::Recorded)
            }
            Crossing::Supersede(_) | Crossing::Abandon if !budget.spend_write() => {
                return (Verdict::Wait(Reason::Budget), None);
            }
            Crossing::Supersede(_) => {
                let displaced = records.record.active;
                self.displaced.entry((shard, displaced)).or_insert(None);
                if let Err(error) = self.reconciler.supersede(gate, shard, volume) {
                    return (self.failed(error), None);
                }
                if let Err(error) = self.reconciler.retire(shard, displaced) {
                    if error == ReconcileError::ForeignVolume {
                        self.displaced.remove(&(shard, displaced));
                    }
                    return (self.failed(error), Some(Replaced::Flipped));
                }
                self.displaced.remove(&(shard, displaced));
                Ok(Replaced::Flipped)
            }
            Crossing::Abandon => (self.reconciler.retire_created(gate, receipt))
                .and_then(|retired| {
                    (self.reconciler).abandon(gate, shard, receipt, &retired, 0, false)
                })
                .map(|_| Replaced::Abandoned),
        };
        match crossed {
            Ok(replaced) => (Verdict::Advance, Some(replaced)),
            Err(error) => (self.failed(error), None),
        }
    }
}
