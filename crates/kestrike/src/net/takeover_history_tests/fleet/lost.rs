use crate::failover::loss::{JudgedTenure, Phase, Receipt, Request};
use crate::failover::records::{
    CreationSource, ERA, EventKind, Host, Lineage, Reach, Record, ShardRecord, VolumeId,
    VolumeRecord, VolumeState,
};
use crate::failover::zone_loop::directory::DiskEntry;
use crate::failover::zone_loop::evidence::{
    InstanceState, ListedVolumeState, VolumeCondition, VolumeStatus,
};
use crate::failover::zone_loop::tests::world::World as ZoneDouble;
use crate::net::ownership::Shard;
use crate::oracle::Tenure;
use crate::storage::device::sim::Media;
use crate::storage::store::{Key, Outcome, Store, Write};
use crate::storage::{MetadataOutcome, PAYLOAD_UNIT_MIN};

use super::super::Event;
use super::faults::{Action, Episode, Trigger};
use super::hosts::{BESIDE, COLD_START, FAULTED, Up, booted};
use super::reconcile::{Aim, Ending, LOSS_ROUNDS};
use super::volumes::Device;
use super::{Fleet, Live, Plant, Purpose, Report, Stopped};

pub(crate) const SINGLE: usize = 5;

pub(crate) const OWNER: usize = 4;

pub(crate) const TERMINATED_ROUNDS: u64 = 120;

pub(crate) const STOPPED_ROUNDS: u64 = 4 * LOSS_ROUNDS;

pub(crate) const PARKED_ROUNDS: u64 = 40;

pub(crate) const REFILLED: u8 = 6;

pub(crate) const COVERED: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Kept,
    Ended,
    EndedAttached,
    Stopped,
    StoppedThenEnded,
    CutOff,
    LateDisk,
    OneDisk,
    SmallDisk,
    ForeignRoot,
    OldDisk,
    Rebound,
    TwoLoops,
    Stops(Written, Ending),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    Claim,
    Issue,
    Create,
    Record,
    Attach,
    Reread,
    Move,
    Retire,
}

impl Written {
    pub(crate) const ALL: [Self; 8] = [
        Self::Claim,
        Self::Issue,
        Self::Create,
        Self::Record,
        Self::Attach,
        Self::Reread,
        Self::Move,
        Self::Retire,
    ];
}

const STOPS_CODE: u8 = 32;

impl Case {
    pub(crate) const WHOLE: [Self; 13] = [
        Self::Kept,
        Self::Ended,
        Self::EndedAttached,
        Self::Stopped,
        Self::StoppedThenEnded,
        Self::CutOff,
        Self::LateDisk,
        Self::OneDisk,
        Self::SmallDisk,
        Self::ForeignRoot,
        Self::OldDisk,
        Self::Rebound,
        Self::TwoLoops,
    ];

    pub(crate) fn stops() -> Vec<Self> {
        let written = Written::ALL.into_iter();
        let cells = written.flat_map(|at| Ending::ALL.map(|ending| Self::Stops(at, ending)));
        cells.collect()
    }

    pub(crate) fn code(self) -> u8 {
        let at = |cases: &[Self]| cases.iter().position(|&of| of == self);
        match self {
            Self::Stops(..) => STOPS_CODE + at(&Self::stops()).expect("a stop") as u8,
            _ => at(&Self::WHOLE).expect("a whole case") as u8,
        }
    }

    pub(crate) fn reach(self, at: usize) -> Reach {
        match (self, at) {
            (Self::EndedAttached, SINGLE) => Reach::Attached,
            (_, SINGLE) | (Self::OneDisk, FAULTED) => Reach::Instance,
            _ => Reach::Shared,
        }
    }

    pub(super) fn script(self) -> Vec<Episode> {
        let on = |trigger, action, heal| Episode {
            trigger,
            scope: vec![OWNER],
            action,
            heal,
        };
        let when = |at: fn(&Fleet<'_>) -> bool, action| on(Trigger::When(at), action, None);
        let ends = |trigger| on(trigger, Action::EndInstance, Some(TERMINATED_ROUNDS));
        let ended = || ends(Trigger::When(booted));
        match self {
            Self::Kept => Vec::new(),
            Self::Ended => vec![ended(), when(refilled, Action::LoseVolume(BESIDE))],
            Self::EndedAttached => vec![
                when(booted, Action::LoseVolume(SINGLE)),
                ends(Trigger::When(lost)),
            ],
            Self::Stopped => vec![when(booted, Action::Crash)],
            Self::StoppedThenEnded => vec![
                when(booted, Action::Crash),
                ends(Trigger::When(long_stopped)),
            ],
            Self::CutOff => {
                let store = Episode {
                    scope: vec![OWNER, super::restarting::owner_actor(OWNER) as usize],
                    ..when(booted, Action::Outage)
                };
                vec![when(booted, Action::Partition), store]
            }
            Self::LateDisk => vec![
                ended(),
                when(row_left, Action::ReconcilerCrash(0)),
                when(started_again, Action::ListDisk(0)),
            ],
            Self::OneDisk => vec![
                Episode {
                    scope: vec![FAULTED, OWNER],
                    ..ended()
                },
                when(lost, Action::LoseVolume(BESIDE)),
            ],
            Self::SmallDisk | Self::ForeignRoot => vec![ended()],
            Self::OldDisk => vec![
                when(booted, Action::SwapDisk(SINGLE)),
                when(refilled, Action::SwapDisk(SINGLE)),
                when(parked_long, Action::BindDisk(SINGLE)),
            ],
            Self::Rebound => vec![
                when(booted, Action::SwapDisk(SINGLE)),
                when(created, Action::BindDisk(SINGLE)),
                when(served_again, Action::LoseVolume(BESIDE)),
            ],
            Self::TwoLoops | Self::Stops(..) => {
                vec![ended(), when(created, Action::ListDisk(0))]
            }
        }
    }

    pub(super) fn disks(self) -> Vec<Disk> {
        let free = |n| Disk::free(n, 5, Reach::Instance);
        let unlisted = |disk| Disk {
            listed: false,
            ..disk
        };
        match self {
            Self::EndedAttached => vec![Disk::free(1, 5, Reach::Attached)],
            Self::LateDisk => vec![unlisted(free(1))],
            Self::SmallDisk => vec![Disk {
                units: Disk::needed() - 1,
                ..free(1)
            }],
            Self::ForeignRoot => {
                let foreign = Disk {
                    root: Some(foreign_root()),
                    ..free(1)
                };
                vec![foreign, Disk::free(2, 2, Reach::Instance)]
            }
            Self::TwoLoops | Self::Stops(..) => {
                vec![unlisted(Disk::free(1, 2, Reach::Instance)), free(2)]
            }
            _ => vec![free(1)],
        }
    }
}

fn lost(fleet: &Fleet<'_>) -> bool {
    !fleet.volumes.lost.is_empty()
}

fn long_stopped(fleet: &Fleet<'_>) -> bool {
    let host = &fleet.hosts[OWNER];
    host.up == Up::Down && fleet.round >= host.stopped + STOPPED_ROUNDS
}

fn row_left(fleet: &Fleet<'_>) -> bool {
    let host = &fleet.hosts[OWNER];
    host.up == Up::Down && fleet.round > host.stopped + TERMINATED_ROUNDS
}

fn started_again(fleet: &Fleet<'_>) -> bool {
    let actor = &fleet.reconcilers[0];
    fleet.recon.ticked.contains(&(0, 1))
        && fleet.round >= actor.started + super::reconcile::AGE_ROUNDS
}

fn created(fleet: &Fleet<'_>) -> bool {
    fleet.made_for(fleet.cells[SINGLE].placement.shard.get()) > 0
}

fn refilled(fleet: &Fleet<'_>) -> bool {
    let sent = fleet.losses.iter().all(|loss| loss.episode.due.is_empty());
    sent && fleet.cells[SINGLE].refilled > 0
}

fn parked_long(fleet: &Fleet<'_>) -> bool {
    let cell = &fleet.cells[SINGLE];
    let since = cell.lost_at.unwrap_or(fleet.round);
    cell.refilled > 0 && cell.recorded.is_some() && fleet.round >= since + PARKED_ROUNDS
}

fn served_again(fleet: &Fleet<'_>) -> bool {
    let cell = &fleet.cells[SINGLE];
    cell.recorded.is_none() && cell.recoveries.len() >= 2
}

fn foreign_root() -> Media {
    let shard = crate::net::ownership::Shard::new(99).expect("a shard");
    let content = |n| super::super::content(n, super::super::first(n));
    crate::storage::warm_sim::tenure_a_on(shard, 1, content).media
}

#[derive(Debug, Clone)]
pub(crate) struct Disk {
    pub(crate) member: usize,
    pub(crate) volume: VolumeId,
    pub(crate) reach: Reach,
    pub(crate) units: u64,
    pub(crate) listed: bool,
    pub(crate) root: Option<Media>,
}

impl Disk {
    pub(crate) fn needed() -> u64 {
        crate::storage::warm_sim::layout().units + PAYLOAD_UNIT_MIN
    }

    pub(crate) fn free(n: u32, member: usize, reach: Reach) -> Self {
        let volume = VolumeId::new(&format!("vol-0d{n:015x}")).expect("a volume ID");
        Self {
            member,
            volume,
            reach,
            units: Self::needed(),
            listed: true,
            root: None,
        }
    }
}

impl Fleet<'_> {
    pub(super) fn cut_off(&self, member: usize) -> bool {
        let mut others = (0..self.hosts.len()).filter(|&other| other != member);
        self.faults.store.borrow().out(member as u32)
            && others.all(|other| !self.faults.links.reaches(member, other))
    }

    fn on_instance(&self, member: usize) -> Vec<usize> {
        let on = |at: &usize| {
            let cell = &self.cells[*at];
            cell.reach == Reach::Instance && cell.holder == member
        };
        (0..self.cells.len()).filter(on).collect()
    }

    pub(super) fn sweep_instance(
        &mut self,
        live: &mut Live<'_>,
        member: usize,
    ) -> Result<(), Stopped> {
        for at in self.on_instance(member) {
            self.sweep_before_loss(live, at)?;
        }
        Ok(())
    }

    pub(super) fn end_instance(
        &mut self,
        live: &mut Live<'_>,
        member: usize,
    ) -> Result<Vec<usize>, Stopped> {
        let mut lost = Vec::new();
        if self.hosts[member].up != Up::Down {
            self.sweep_instance(live, member)?;
            lost = self.lose_host(live, member, Up::Down)?;
        }
        for at in self.on_instance(member) {
            self.lose_disk(at);
            let cell = &mut self.cells[at];
            cell.device = Device::Lost;
            cell.world.events.push(Event::VolumeLost);
        }
        self.list_instance(member, InstanceState::Terminated);
        Ok(lost)
    }

    fn lose_disk(&mut self, at: usize) {
        let shard = self.cells[at].placement.shard;
        if !self.volumes.lost.contains(&shard.get()) {
            self.volumes.lost.push(shard.get());
        }
        self.open_fault(shard);
        self.volumes.lost_at = Some(self.round);
    }

    pub(super) fn unlist_instance(&mut self, member: usize) {
        let of = self.topology.members[member];
        if let Some(double) = self.double(of.zone) {
            double.instances.retain(|row| row.instance != of.instance);
        }
    }

    pub(super) fn list_disk(&mut self, index: usize) {
        self.disks[index].listed = true;
        let disk = self.disks[index].clone();
        let of = self.topology.members[disk.member];
        if let Some(double) = self.double(of.zone) {
            list_volume(double, &disk, of.instance);
        }
    }

    pub(super) fn listed_disks(&self, zone: crate::failover::standbys::Zone) -> Vec<DiskEntry> {
        let members = &self.topology.members;
        let seeded = (self.cells.iter().zip(&self.topology.placements))
            .filter(|(cell, _)| cell.reach != Reach::Shared)
            .map(|(cell, placed)| (placed.owner, placed.volume, cell.reach, Disk::needed()));
        let bound = (self.disks.iter().filter(|disk| disk.listed))
            .map(|disk| (disk.member, disk.volume, disk.reach, disk.units));
        let entry = |(member, volume, reach, units): (usize, _, _, _)| DiskEntry {
            host: members[member].host,
            volume,
            reach,
            units,
        };
        let rows = seeded.chain(bound);
        rows.filter(|(member, ..)| members[*member].zone == zone)
            .map(entry)
            .collect()
    }

    pub(super) fn disk_edits(&self) -> u64 {
        let seeded = self.config.scenario.disks();
        let edited = self.disks.iter().zip(&seeded);
        edited
            .filter(|(now, then)| now.listed != then.listed)
            .count() as u64
    }

    pub(super) fn medium_of(&self, volume: VolumeId) -> Option<Media> {
        let disk = self.disks.iter().find(|disk| disk.volume == volume)?;
        disk.root.clone()
    }

    pub(super) fn assert_foreign_roots_stand(&self) {
        for disk in &self.disks {
            let written = |root: &Media| *root.borrow() != *foreign_root().borrow();
            assert!(
                !disk.root.as_ref().is_some_and(written),
                "the disk {} with another root took a write",
                disk.volume.as_str()
            );
        }
    }

    pub(super) fn swap_disk(&mut self, live: &mut Live<'_>, at: usize) -> Result<(), Stopped> {
        self.sweep_before_loss(live, at)?;
        self.kill(live, at)?;
        self.lose_disk(at);
        let blank = || crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
        let cell = &mut self.cells[at];
        let other = cell.displaced.clone().unwrap_or_else(blank);
        cell.recorded = Some(std::mem::replace(&mut cell.world.a.media, other));
        Ok(())
    }

    pub(super) fn bind_disk(&mut self, at: usize) {
        let cell = &mut self.cells[at];
        cell.world.a.media = cell.recorded.take().expect("the recorded disk's medium");
        self.leave_displaced(at);
        self.restarts.push_back(at);
    }

    pub(super) fn held_objects(&self, at: usize) -> std::ops::RangeInclusive<u8> {
        let first = self.config.shape.objects + 2;
        match self.cells[at].refilled {
            0 => 1..=self.config.shape.objects,
            _ => first..=first + REFILLED - 1,
        }
    }

    pub(super) fn refill(&mut self, live: &mut Live<'_>, at: usize) -> Result<(), Stopped> {
        self.drain(live)?;
        let first = self.config.shape.objects + 2;
        let last = first + REFILLED - 1;
        for n in first..last {
            let Some(serving) = live[at].as_mut() else {
                return Ok(());
            };
            let mut turn = super::cell_turn(&mut self.flights, at);
            let filled = super::filled(&mut self.cells[at].world, serving, n, &mut turn);
            drop(turn);
            self.cells[at].refilled += u32::from(filled);
        }
        self.cells[at].refilled += u32::from(self.acknowledge(live, at, (last, first)));
        self.cover(live, at, COVERED);
        for n in first + 1..=last {
            self.cells[at].requested.push(n);
            self.send(live, at, n, Purpose::Neighbour);
            self.drain(live)?;
        }
        Ok(())
    }

    fn cover(&mut self, live: &mut Live<'_>, at: usize, n: u8) {
        let Some(serving) = live[at].as_mut() else {
            return;
        };
        let held = super::super::hold(serving, n).is_ok();
        let mut turn = super::cell_turn(&mut self.flights, at);
        let world = &mut self.cells[at].world;
        let covered = held && super::duties_acknowledged(world, serving, n, &mut turn);
        drop(turn);
        if covered {
            self.cells[at].invalidated.insert(n);
        }
    }

    pub(super) fn park_on_device(
        &mut self,
        (at, member): (usize, usize),
        run: crate::host::link::Run,
        exit: &crate::host::Exit,
    ) {
        let cell = &self.cells[at];
        if cell.reach == Reach::Shared {
            return;
        }
        if let crate::host::Exit::Held { .. } = exit {
            self.restarts.push_back(at);
            return;
        }
        let of = self.topology.members[member];
        let holder = super::holder_on(cell.placement.volume, of.host, of.instance);
        let key = (&holder, cell.placement.shard, run);
        let parked = crate::host::recover_reach_tests::parked_on_device(key, exit);
        if parked.is_some() {
            self.park_retired((at, member), exit, parked);
        }
    }

    pub(super) fn leave_displaced(&mut self, at: usize) {
        while self.cells[at].reach != Reach::Shared
            && let Some(index) = self.parks.iter().position(|parked| parked.at == at)
        {
            self.leave_park(index, None);
        }
    }

    pub(super) fn made_for(&self, shard: u32) -> usize {
        let cell = &self.cells[shard as usize - 1];
        if cell.reach == Reach::Shared {
            let created = self.volumes.created.iter();
            return created.filter(|(of, _)| *of == shard).count();
        }
        let seeded = |volume: &VolumeId| {
            let mut placed = self.topology.placements.iter();
            placed.any(|placement| placement.volume == *volume)
        };
        let store = self.store.0.borrow();
        let named = store.keys().filter(|key| {
            let Key::Volume(volume) = key else {
                return false;
            };
            let item = store.current(key).expect("a stored volume record");
            let record = VolumeRecord::decode(&item.value).expect("a volume record");
            !seeded(volume) && record.shard == Some(cell.placement.shard)
        });
        named.count()
    }

    pub(super) fn stop_aim(&self, written: Written) -> Option<Aim> {
        if !self.recon.crashed.is_empty() || self.volumes.lost.is_empty() {
            return None;
        }
        let placed = self.topology.placements[SINGLE];
        let receipt = Key::Replacement(placed.shard);
        Some(match written {
            Written::Claim => Aim::Write(receipt, 0),
            Written::Issue => Aim::Write(receipt, 1),
            Written::Create => Aim::Spare(0),
            Written::Record => Aim::Write(receipt, 2),
            Written::Attach => Aim::Spare(1),
            Written::Reread => Aim::Spare(2),
            Written::Move => Aim::Flip(placed.shard),
            Written::Retire => Aim::Write(Key::Volume(placed.volume), 0),
        })
    }
}

pub(super) fn list_volume(
    double: &mut ZoneDouble,
    disk: &Disk,
    instance: crate::failover::attachments::InstanceId,
) {
    if disk.reach != Reach::Attached || !disk.listed {
        return;
    }
    let condition = VolumeCondition {
        state: ListedVolumeState::InUse,
        status: VolumeStatus::Ok,
    };
    double.volume(disk.volume, condition);
    double.shape(disk.volume, disk.units, None);
    double.attach(disk.volume, instance);
}
const MOVE_ROUNDS: u64 = 60;

impl Fleet<'_> {
    pub(super) fn plant_move(&mut self) {
        let due = self.round >= self.host_start + MOVE_ROUNDS && self.booted_all();
        let faulted = lost(self) || self.faults.fired.iter().all(Option::is_some);
        let at = (0..self.cells.len()).find(|&at| self.config.planted_at(Plant::UnprovedMove, at));
        if let Some(at) = at.filter(|_| due && faulted && !self.planted) {
            self.planted = true;
            self.move_unproved(at, self.disks[0].clone());
        }
    }

    pub(super) fn move_unproved(&mut self, at: usize, disk: Disk) {
        let record = self.record_now(at);
        let of = self.topology.members[disk.member];
        let mut store = self.store.clone();
        let mut write = |key: Key, write: Write| {
            let outcome = Store::write(&mut store, &key, &write);
            assert!(
                matches!(outcome, Outcome::Committed(_)),
                "{key:?} {outcome:?}"
            );
        };
        let generation =
            crate::failover::flip::next_generation(&record).expect("a next generation");
        let receipt = Receipt {
            request: Request {
                namespace: record.namespace,
                shard: record.shard,
                generation,
            },
            layout: crate::storage::warm_sim::layout(),
            attempt: 1,
            phase: Phase::Created(disk.volume),
            held: false,
            released: false,
            fence: None,
            judged: Some(JudgedTenure {
                owner: record.owner,
                attempts: record.attempts,
                committed: true,
            }),
            cause: crate::failover::loss::Cause::Loss,
        };
        write(
            Key::Replacement(record.shard),
            Write::Create(receipt.encode()),
        );
        let mut created = VolumeRecord {
            volume: disk.volume,
            state: VolumeState::Fresh,
            source: CreationSource::Provisioned,
            lineage: Lineage::None,
            modification: None,
            layout: receipt.layout,
            next: 0,
            forced: false,
            fence: 0,
            pairs: Vec::new(),
            events: Vec::new(),
            shard: Some(record.shard),
        };
        created.push(EventKind::Attach, of.host, ERA);
        created.events[0].instance = Some(of.instance);
        write(Key::Volume(disk.volume), Write::Create(created.encode()));
        let mut client = crate::storage::store_tests::client(&self.store);
        let read = client
            .read::<ShardRecord>(Key::Shard(record.shard))
            .expect("the shard record");
        let moved = client.supersede(&read, disk.volume, of.host);
        moved.expect("the shard write");
    }
}

pub(crate) const MOVED_ONCE: &str = "witness one-new-generation missing";
pub(crate) const UNMOVED: &str = "witness host-down-with-its-shard-named missing";
pub(crate) const UNFIT: &str = "witness shard-that-no-disk-fits missing";
pub(crate) const REBOUND: &str = "witness recorded-disk-served-on missing";
pub(crate) const REFILLED_AGAIN: &str = "witness refilled-objects-served missing";

pub(crate) fn witnesses(report: &Report, case: Case) -> Vec<(bool, &'static str)> {
    let shard = report.shards[SINGLE].placement.shard.get();
    let named = (report.recon.blockers.iter()).any(|(_, of, ..)| *of == shard);
    let rises = |by: u64| {
        let mut replaced = report.volumes.lost.iter().zip(&report.evidence.replaced);
        let rise = replaced.find(|(of, _)| **of == shard);
        rise.is_some_and(|(_, (rise, _))| *rise == by)
    };
    let neighbour = report.shards[SINGLE].neighbour;
    let filled = neighbour.offered > 0 && neighbour.served == neighbour.offered;
    match case {
        Case::Kept => Vec::new(),
        Case::Stopped | Case::CutOff => {
            vec![(report.hosts.host_losses == 1 && named, UNMOVED)]
        }
        Case::SmallDisk => vec![(rises(0) && !unfit(report, shard).is_empty(), UNFIT)],
        Case::OneDisk => vec![
            (rises(0) && !unfit(report, shard).is_empty(), UNFIT),
            (report.volumes.cold.len() == 2, COLD_START),
        ],
        Case::Rebound => vec![
            (rises(0), REBOUND),
            (report.volumes.cold.len() == 1, COLD_START),
        ],
        Case::ForeignRoot => vec![(rises(2), MOVED_ONCE), (filled, REFILLED_AGAIN)],
        _ => vec![(rises(1), MOVED_ONCE), (filled, REFILLED_AGAIN)],
    }
}

fn unfit(report: &Report, shard: u32) -> Vec<String> {
    use crate::failover::zone_loop::actuate::Verdict;
    use crate::failover::zone_loop::plan::Step;
    let waits = report
        .recon
        .outcomes
        .iter()
        .filter_map(|row| match (row.step, row.verdict) {
            (Step::Replace { shard: of, .. }, Verdict::Wait(reason)) if of.get() == shard => {
                Some(format!("{reason:?}"))
            }
            _ => None,
        });
    let distinct: std::collections::BTreeSet<String> = waits.collect();
    distinct
        .into_iter()
        .filter(|reason| reason.starts_with("NoDisk("))
        .collect()
}

pub(crate) fn line(report: &Report) -> String {
    let moved: Vec<String> = (moves(report).iter())
        .map(|moved| {
            let Moved {
                shard,
                reach,
                ticks,
                ..
            } = moved;
            format!("shard {shard} {reach:?} answered {ticks} ticks behind its decision")
        })
        .collect();
    let waits: Vec<String> = (report.shards.iter())
        .map(|row| row.placement.shard.get())
        .flat_map(|shard| {
            let waits = unfit(report, shard).into_iter();
            waits.map(move |reason| format!("shard {shard} {reason}"))
        })
        .collect();
    format!("replacements {moved:?} without a disk {waits:?}")
}

pub(crate) fn attached_first(report: &Report, volume: VolumeId) -> Option<Host> {
    let mut histories = report.evidence.volume_histories.iter();
    let (_, versions) = histories.find(|(of, _)| *of == volume)?;
    let recorded = versions
        .iter()
        .find_map(|(_, record)| record.events.first());
    recorded.map(|event| event.host)
}

pub(crate) struct Moved {
    pub(crate) shard: u32,
    pub(crate) reach: Reach,
    pub(crate) answered: u64,
    pub(crate) ticks: u64,
}

pub(crate) fn decided(report: &Report, shard: u32) -> Option<u64> {
    use crate::failover::zone_loop::actuate::Verdict;
    use crate::failover::zone_loop::plan::Step;
    let decides = |row: &&super::reconcile::Stepped| {
        let replaces = matches!(row.step, Step::Replace { shard: of, .. } if of.get() == shard);
        replaces && row.verdict == Verdict::Advance
    };
    let first = report.recon.outcomes.iter().find(decides);
    first.map(|row| row.round)
}

pub(crate) fn moves(report: &Report) -> Vec<Moved> {
    use super::reconcile::TICK_ROUNDS;
    let scenario = report.config.scenario;
    let moved = report.volumes.lost.iter().filter_map(|&shard| {
        let decided = decided(report, shard)?;
        let answers = |&&(of, sent, _): &&(u32, u64, u64)| of == shard && sent >= decided;
        let &(.., answered) = report.hosts.sweeps.iter().find(answers)?;
        Some(Moved {
            shard,
            reach: scenario.reach(shard as usize - 1),
            answered,
            ticks: (answered - decided).div_ceil(TICK_ROUNDS),
        })
    });
    moved.collect()
}

pub(crate) fn device_parks(
    report: &Report,
) -> impl Iterator<Item = (Shard, Tenure, MetadataOutcome)> + '_ {
    use crate::host::{Exit, Refusal};
    report.hosts.parks.iter().filter_map(|park| {
        let Exit::Refused(Refusal::Device { outcome, tenure }) = &park.exit else {
            return None;
        };
        let shard = Shard::new(park.shard).expect("a parked shard");
        Some((shard, super::owners::tenure_at(*tenure), *outcome))
    })
}

pub(crate) fn parked_over(report: &Report, bring_up: (Shard, Tenure)) -> bool {
    device_parks(report).any(|(shard, tenure, _)| (shard, tenure) == bring_up)
}

pub(crate) fn silent_to_the_end(report: &Report, settled: &super::oracles::Settled) -> bool {
    use crate::failover::zone_loop::status::Blocker;
    let cut_off = report.config.scenario == super::hosts::Scenario::SingleLoss(Case::CutOff);
    let shard = report.shards[SINGLE].placement.shard;
    cut_off && settled.shard == shard && settled.blocker == Some(Blocker::LossUnconfirmed)
}
