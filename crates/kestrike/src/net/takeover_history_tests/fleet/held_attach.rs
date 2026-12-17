//! A thread-local case holds one zone loop's attach request outstanding while the fleet continues.

use std::cell::RefCell;

use crate::failover::attachments::InstanceId;
use crate::failover::records::{EventKind, Host, VolumeId};
use crate::failover::zone_loop::sources::Attacher;
use crate::failover::zone_loop::tests::world::DetachFault;

use super::reconcile::Status;
use super::{Fleet, Live, Purpose};

/// `Land` specifies when the zone double lands the held request, in rounds behind its entry's gone mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Land {
    #[default]
    Unset,
    Never(u64),
    Behind(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) volume: VolumeId,
    pub(crate) instance: InstanceId,
    pub(crate) cell: usize,
    pub(crate) host: Host,
    pub(crate) member: usize,
    pub(crate) round: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Stall {
    pub(crate) actor: usize,
    pub(crate) only: Option<usize>,
    pub(crate) second: Option<usize>,
    pub(crate) second_after: u64,
    pub(crate) refuse: bool,
    pub(crate) land: Land,
    pub(crate) lingers: bool,
    pub(crate) observe: u64,
    pub(crate) held: Option<Held>,
    pub(crate) refused: u32,
    pub(crate) named: Option<u64>,
    pub(crate) ended: Option<u64>,
    pub(crate) gone: Option<u64>,
    pub(crate) landed: Option<u64>,
    pub(crate) breaks: Vec<String>,
    pub(crate) unlisted: Option<u64>,
    pub(crate) exit: Option<(u64, String)>,
    pub(crate) torn: Option<u64>,
    pub(crate) done: Option<u64>,
    pub(crate) sent: u32,
    pub(crate) exact: [u32; 2],
    pub(crate) missing: [u32; 2],
    pub(crate) unserved: [u32; 2],
    pub(crate) no_tenure: [u32; 2],
    pub(crate) interrupted: u32,
    pub(crate) calls: u64,
    pub(crate) listed_at: Vec<u64>,
    pub(crate) trace: Vec<String>,
    pub(crate) last: String,
}

thread_local! {
    pub(crate) static STALL: RefCell<Option<Stall>> = const { RefCell::new(None) };
}

fn with<T>(read: impl FnOnce(&mut Stall) -> T) -> Option<T> {
    STALL.with(|stall| stall.borrow_mut().as_mut().map(read))
}

pub(super) fn stops(r: usize) -> bool {
    with(|stall| stall.actor == r && stall.held.is_some()).unwrap_or(false)
}

pub(super) fn second() -> Option<usize> {
    with(|stall| stall.second).flatten()
}

pub(super) fn second_due(fleet: &Fleet<'_>) -> bool {
    let due = with(|stall| {
        let named = stall.named?;
        Some(fleet.round >= named + stall.second_after)
    });
    due.flatten().unwrap_or(false)
}

pub(super) fn refuses(volume: VolumeId, instance: InstanceId) -> bool {
    let refuses = with(|stall| {
        let held = stall.held.as_ref()?;
        let pair = (held.volume, held.instance) == (volume, instance);
        let refuses = stall.refuse && stall.landed.is_none() && pair;
        stall.refused += u32::from(refuses);
        Some(refuses)
    });
    refuses.flatten().unwrap_or(false)
}

pub(super) fn settled(served: bool, missing: bool) {
    with(|stall| {
        let phase = usize::from(stall.landed.is_some());
        match (served, missing) {
            (true, _) => stall.exact[phase] += 1,
            (false, true) => stall.missing[phase] += 1,
            (false, false) => stall.unserved[phase] += 1,
        }
    });
}

pub(super) fn interrupted() {
    with(|stall| stall.interrupted += 1);
}

impl Fleet<'_> {
    pub(super) fn stall_armed(&self, r: usize) -> Option<Option<VolumeId>> {
        let only = with(|stall| (stall.actor == r && stall.held.is_none()).then_some(stall.only));
        let only = only.flatten()?;
        Some(only.map(|at| self.cells[at].placement.volume))
    }

    pub(super) fn stall_held(&mut self, r: usize, volume: VolumeId, instance: InstanceId) {
        let cell = (self.cells.iter()).position(|cell| cell.placement.volume == volume);
        let mut members = self.topology.members.iter();
        let member = members.position(|member| member.instance == instance);
        let (Some(cell), Some(member)) = (cell, member) else {
            panic!("a held attach of {volume:?} to {instance:?} names no cell or member");
        };
        let held = Held {
            volume,
            instance,
            cell,
            host: self.topology.members[member].host,
            member,
            round: self.round,
        };
        let actor = &mut self.reconcilers[r];
        actor.zone_loop = None;
        actor.status = Status::Down { until: u64::MAX };
        actor.effects.borrow_mut().dead = false;
        with(|stall| {
            stall.trace.push(format!(
                "round {}: held, cell {cell} member {member}",
                held.round
            ));
            stall.held = Some(held);
        });
    }

    pub(super) fn stall_open(&self) -> bool {
        let flying = (self.flights.iter()).any(|flight| flight.purpose == Purpose::Probe);
        let open = with(|stall| match (&stall.held, stall.done) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(done)) => self.round < done,
        });
        flying || open.unwrap_or(false)
    }

    pub(super) fn stall_land(&mut self) {
        let Some(held) = with(|stall| stall.held.clone()).flatten() else {
            return;
        };
        let round = self.round;
        let (_, record) = self.volume_read(held.cell);
        let kind = record.latest(held.host).map(|(_, event)| event.kind);
        let shard = self.record_now(held.cell);
        let named = shard.standby == Some(held.host);
        let due = with(|stall| {
            if stall.named.is_none() && named {
                stall.named = Some(round);
            }
            if stall.ended.is_none() && kind == Some(EventKind::Ended) {
                stall.ended = Some(round);
            }
            if stall.gone.is_none() && kind == Some(EventKind::Gone) {
                stall.gone = Some(round);
            }
            if stall.done.is_none() && round > held.round + 1_500 {
                stall
                    .trace
                    .push(format!("round {round}: closed at the cap"));
                stall.done = Some(round);
            }
            let behind = |rounds: u64| stall.gone.is_some_and(|gone| round >= gone + rounds);
            match stall.land {
                Land::Unset => {
                    stall.done.get_or_insert(round);
                    false
                }
                Land::Never(rounds) if stall.done.is_none() && behind(rounds) => {
                    stall.done = Some(round + stall.observe);
                    false
                }
                Land::Behind(rounds) => stall.landed.is_none() && behind(rounds),
                _ => false,
            }
        });
        let zone = self.zone_of(held.cell);
        let double = self.double(zone).expect("the held volume's zone double");
        if due == Some(true) {
            let before = double.breaks.len();
            let reply = Attacher::attach(double, held.volume, held.instance);
            let breaks = double.breaks[before..].to_vec();
            let lingers = with(|stall| {
                stall.landed = Some(round);
                stall.done = Some(round + stall.observe);
                stall.trace.push(format!(
                    "round {round}: landed, reply {reply:?}, breaks {breaks:?}"
                ));
                stall.breaks = breaks;
                stall.lingers
            });
            if lingers == Some(true) {
                double.faults.detach.push_back(DetachFault::Lingers);
            }
        }
        let listed = (double.volumes.iter()).find(|listed| listed.volume == held.volume);
        let listed = listed.map(|listed| listed.attachments.clone());
        let shown = (listed.iter().flatten()).any(|name| name == held.instance.as_str());
        let calls = self.listings.calls();
        let calls = (calls.iter()).find(|(volume, _)| *volume == held.volume);
        let calls = calls.map_or(0, |(_, calls)| calls.0 + calls.1);
        let line = format!(
            "entry {kind:?} standby {:?} owner {:?} listed {listed:?} flips {}",
            shard.standby.map(Host::get),
            shard.owner.get(),
            self.cells[held.cell].flip_requests,
        );
        with(|stall| {
            if stall.calls != calls {
                stall.calls = calls;
                stall.listed_at.push(round - 1);
            }
            if stall.landed.is_some() && stall.unlisted.is_none() && !shown {
                stall.unlisted = Some(round);
            }
            if stall.last != line {
                stall.trace.push(format!("round {round}: {line}"));
                stall.last = line;
            }
        });
    }

    pub(super) fn stall_probe(&mut self, live: &mut Live<'_>) {
        let round = self.round;
        let objects = self.config.shape.objects;
        let Some(at) = with(|stall| stall.held.as_ref().map(|held| held.cell)).flatten() else {
            return;
        };
        let exit = live[at].as_ref().map(|serving| serving.duty_exit.clone());
        if matches!(exit, Some(Some(_))) {
            let before = self.flights.len();
            let probes = |flight: &super::Flight| flight.purpose == Purpose::Probe;
            self.flights
                .retain(|flight| !(probes(flight) && flight.at == at));
            let cut = (before - self.flights.len()) as u32;
            with(|stall| stall.interrupted += cut);
        }
        let flying = (self.flights.iter()).any(|flight| flight.purpose == Purpose::Probe);
        let probe = with(|stall| {
            if stall.done.is_some_and(|done| round >= done) {
                return None;
            }
            let phase = usize::from(stall.landed.is_some());
            match &exit {
                None => {
                    if stall.torn.is_none() {
                        stall.torn = Some(round);
                        stall
                            .trace
                            .push(format!("round {round}: no tenure of the shard"));
                    }
                    stall.no_tenure[phase] += u32::from(stall.gone.is_some());
                    None
                }
                Some(Some(exit)) => {
                    if stall.exit.is_none() {
                        stall.exit = Some((round, format!("{exit:?}")));
                        stall.trace.push(format!("round {round}: exit {exit:?}"));
                    }
                    None
                }
                Some(None) => {
                    stall.gone?;
                    if flying {
                        return None;
                    }
                    let n = 2 + (stall.sent % u32::from(objects - 1)) as u8;
                    stall.sent += 1;
                    Some(n)
                }
            }
        });
        if let Some(n) = probe.flatten() {
            self.send(live, at, n, Purpose::Probe);
        }
    }
}
