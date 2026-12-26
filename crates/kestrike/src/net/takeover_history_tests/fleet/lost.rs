use crate::failover::loss::{JudgedTenure, Phase, Receipt, Request};
use crate::failover::records::{
    CreationSource, ERA, EventKind, Lineage, Reach, Record, ShardRecord, VolumeId, VolumeRecord,
    VolumeState,
};
use crate::failover::zone_loop::evidence::InstanceState;
use crate::storage::PAYLOAD_UNIT_MIN;
use crate::storage::store::{Key, Outcome, Store, Write};

use super::super::Event;
use super::faults::{Action, Episode, Trigger};
use super::hosts::{Up, booted};
use super::reconcile::LOSS_ROUNDS;
use super::volumes::Device;
use super::{Fleet, Live, Plant, Report, Stopped};

pub(crate) const SINGLE: usize = 5;

pub(crate) const OWNER: usize = 4;

pub(crate) const TERMINATED_ROUNDS: u64 = 200;

pub(crate) const STOPPED_ROUNDS: u64 = 4 * LOSS_ROUNDS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Kept,
    Ended,
    Stopped,
    StoppedThenEnded,
    CutOff,
}

impl Case {
    pub(crate) const ALL: [Self; 5] = [
        Self::Kept,
        Self::Ended,
        Self::Stopped,
        Self::StoppedThenEnded,
        Self::CutOff,
    ];

    pub(crate) fn code(self) -> u8 {
        let at = Self::ALL.iter().position(|&of| of == self);
        at.expect("a listed case") as u8
    }

    pub(crate) fn reach(self, at: usize) -> Reach {
        match at {
            SINGLE => Reach::Instance,
            _ => Reach::Shared,
        }
    }

    pub(super) fn script(self) -> Vec<Episode> {
        let host = |trigger, action, heal| Episode {
            trigger,
            scope: vec![OWNER],
            action,
            heal,
        };
        let ends = |trigger| host(trigger, Action::EndInstance, Some(TERMINATED_ROUNDS));
        let stops = || host(Trigger::When(booted), Action::Crash, None);
        match self {
            Self::Kept => Vec::new(),
            Self::Ended => vec![ends(Trigger::When(booted))],
            Self::Stopped => vec![stops()],
            Self::StoppedThenEnded => vec![stops(), ends(Trigger::When(long_stopped))],
            Self::CutOff => {
                let store = Episode {
                    scope: vec![
                        OWNER,
                        super::duty_actor(SINGLE) as usize,
                        super::restarting::owner_actor(OWNER) as usize,
                    ],
                    ..host(Trigger::When(booted), Action::Outage, None)
                };
                vec![host(Trigger::When(booted), Action::Partition, None), store]
            }
        }
    }

    pub(super) fn disks(self) -> Vec<Disk> {
        vec![Disk::free(1, 5, Reach::Instance)]
    }
}

fn long_stopped(fleet: &Fleet<'_>) -> bool {
    let host = &fleet.hosts[OWNER];
    host.up == Up::Down && fleet.round >= host.stopped + STOPPED_ROUNDS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Disk {
    pub(crate) member: usize,
    pub(crate) volume: VolumeId,
    pub(crate) reach: Reach,
    pub(crate) units: u64,
    pub(crate) listed: bool,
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
            let cell = &mut self.cells[at];
            cell.device = Device::Lost;
            cell.world.events.push(Event::VolumeLost);
            self.volumes.lost.push(cell.placement.shard.get());
            self.volumes.lost_at = Some(self.round);
        }
        self.list_instance(member, InstanceState::Terminated);
        Ok(lost)
    }

    pub(super) fn unlist_instance(&mut self, member: usize) {
        let of = self.topology.members[member];
        if let Some(double) = self.double(of.zone) {
            double.instances.retain(|row| row.instance != of.instance);
        }
    }

    pub(super) fn swap_disk(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
        on: bool,
    ) -> Result<(), Stopped> {
        if on {
            self.kill(live, at)?;
        }
        let cell = &mut self.cells[at];
        let slotted = &mut cell.world.a.media;
        match on {
            true => {
                let blank =
                    || crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
                let other = cell.displaced.clone().unwrap_or_else(blank);
                cell.recorded = Some(std::mem::replace(slotted, other));
            }
            false => {
                *slotted = cell.recorded.take().expect("the recorded disk's medium");
                self.restarts.push_back(at);
            }
        }
        Ok(())
    }
}

pub(crate) const MOVED_ONCE: &str = "witness one-new-generation missing";
pub(crate) const UNMOVED: &str = "witness host-down-with-its-shard-named missing";

pub(crate) fn witnesses(report: &Report, case: Case) -> Vec<(bool, &'static str)> {
    let shard = report.shards[SINGLE].placement.shard.get();
    let named = (report.recon.blockers.iter()).any(|(_, of, ..)| *of == shard);
    match case {
        Case::Kept => Vec::new(),
        Case::Ended | Case::StoppedThenEnded => vec![(
            report.volumes.lost == [shard] && report.evidence.replaced == [(1, 1)],
            MOVED_ONCE,
        )],
        Case::Stopped | Case::CutOff => {
            vec![(report.hosts.host_losses == 1 && named, UNMOVED)]
        }
    }
}

impl Fleet<'_> {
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
}

const MOVE_ROUNDS: u64 = 60;

impl Fleet<'_> {
    pub(super) fn plant_move(&mut self) {
        let due = self.round >= self.host_start + MOVE_ROUNDS && self.booted_all();
        let faulted = self.faults.fired.iter().all(Option::is_some);
        let at = (0..self.cells.len()).find(|&at| self.config.planted_at(Plant::UnprovedMove, at));
        if let Some(at) = at.filter(|_| due && faulted && !self.planted) {
            self.planted = true;
            self.move_unproved(at, self.disks[0]);
        }
    }

    fn move_unproved(&mut self, at: usize, disk: Disk) {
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
