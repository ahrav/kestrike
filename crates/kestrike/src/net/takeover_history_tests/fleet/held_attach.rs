//! A thread-local case holds one zone loop's attach request outstanding while the fleet continues.

use std::cell::RefCell;

use crate::failover::attachments::InstanceId;
use crate::failover::records::{EventKind, Host, VolumeId};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::sources::Attacher;
use crate::failover::zone_loop::tests::world::DetachFault;

use super::reconcile::Status;
use super::{Fleet, Live};

/// `Land` specifies when the zone double lands the held request, in rounds behind its entry's gone mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Land {
    #[default]
    Unset,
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
    pub(crate) sent: bool,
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
    pub(crate) named: Option<u64>,
    pub(crate) gone: Option<u64>,
    pub(crate) landed: Option<u64>,
    pub(crate) breaks: Vec<String>,
    pub(crate) exit: Option<(u64, String)>,
    pub(crate) no_tenure: u32,
    pub(crate) done: Option<u64>,
}

thread_local! {
    static STALL: RefCell<Option<Stall>> = const { RefCell::new(None) };
}

#[must_use = "the held attach case disarms when the guard drops"]
pub(crate) struct Armed(std::marker::PhantomData<*const ()>);

impl Armed {
    pub(crate) fn hold(stall: Stall) -> Self {
        STALL.with(|armed| {
            let mut armed = armed.borrow_mut();
            assert!(armed.is_none(), "a held attach case is armed already");
            *armed = Some(stall);
        });
        Self(std::marker::PhantomData)
    }

    pub(crate) fn observed(self) -> Option<Stall> {
        STALL.with(|armed| armed.borrow_mut().take())
    }
}

impl Drop for Armed {
    fn drop(&mut self) {
        STALL.with(|armed| drop(armed.borrow_mut().take()));
    }
}

pub(crate) fn armed() -> bool {
    STALL.with(|armed| armed.borrow().is_some())
}

pub(crate) fn refuse_armed(entry: &str) {
    assert!(
        !armed(),
        "a held attach case is armed, and {entry} stands for a run that stops no loop"
    );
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
        Some(stall.refuse && stall.landed.is_none() && pair)
    });
    refuses.flatten().unwrap_or(false)
}

impl Fleet<'_> {
    pub(super) fn stall_armed(&self, r: usize) -> Option<Option<VolumeId>> {
        let only = with(|stall| (stall.actor == r && stall.held.is_none()).then_some(stall.only));
        let only = only.flatten()?;
        Some(only.map(|at| self.cells[at].placement.volume))
    }

    fn stall_step(&self, step: &Step, only: Option<VolumeId>) -> Option<(VolumeId, InstanceId)> {
        let Step::Attach { shard, host, .. } = *step else {
            return None;
        };
        let cell = (self.cells.iter()).find(|cell| cell.placement.shard == shard)?;
        let volume = cell.placement.volume;
        let mut members = self.topology.members.iter();
        let member = members.find(|member| member.host == host)?;
        only.is_none_or(|of| of == volume)
            .then_some((volume, member.instance))
    }

    pub(super) fn stall_planned(&self, survey: &Survey, only: Option<VolumeId>) -> bool {
        let mut steps = survey.plan().steps.iter();
        steps.any(|step| self.stall_step(step, only).is_some())
    }

    pub(super) fn stall_refused(
        &self,
        outcomes: &[Outcome],
        only: Option<VolumeId>,
    ) -> Option<(VolumeId, InstanceId)> {
        let refused = Verdict::Wait(Reason::Overrun);
        let mut late = outcomes.iter().filter(|outcome| outcome.verdict == refused);
        late.find_map(|outcome| self.stall_step(&outcome.step, only))
    }

    pub(super) fn stall_held(&mut self, r: usize, pair: (VolumeId, InstanceId), sent: bool) {
        let (volume, instance) = pair;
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
            sent,
        };
        let actor = &mut self.reconcilers[r];
        actor.zone_loop = None;
        actor.status = Status::Down { until: u64::MAX };
        actor.effects.borrow_mut().dead = false;
        with(|stall| stall.held = Some(held));
    }

    pub(super) fn stall_open(&self) -> bool {
        let open = with(|stall| match (&stall.held, stall.done) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(_), Some(done)) => self.round < done,
        });
        open.unwrap_or(false)
    }

    pub(super) fn stall_land(&mut self) {
        let Some(held) = with(|stall| stall.held.clone()).flatten() else {
            return;
        };
        let round = self.round;
        let (_, record) = self.volume_read(held.cell);
        let kind = record.latest(held.host).map(|(_, event)| event.kind);
        let named = self.record_now(held.cell).standby == Some(held.host);
        let due = with(|stall| {
            if stall.named.is_none() && named {
                stall.named = Some(round);
            }
            if stall.gone.is_none() && kind == Some(EventKind::Gone) {
                stall.gone = Some(round);
            }
            if stall.done.is_none() && round > held.round + 1_500 {
                stall.done = Some(round);
            }
            let behind = |rounds: u64| stall.gone.is_some_and(|gone| round >= gone + rounds);
            match stall.land {
                Land::Unset => {
                    stall.done.get_or_insert(round);
                    false
                }
                Land::Behind(rounds) if stall.done.is_none() && behind(rounds) => {
                    stall.done = Some(round + stall.observe);
                    held.sent
                }
                Land::Behind(_) => false,
            }
        });
        if due != Some(true) {
            return;
        }
        let zone = self.zone_of(held.cell);
        let double = self.double(zone).expect("the held volume's zone double");
        let before = double.breaks.len();
        let _ = Attacher::attach(double, held.volume, held.instance);
        let breaks = double.breaks[before..].to_vec();
        let lingers = with(|stall| {
            stall.landed = Some(round);
            stall.breaks = breaks;
            stall.lingers
        });
        if lingers == Some(true) {
            double.faults.detach.push_back(DetachFault::Lingers);
        }
    }

    pub(super) fn stall_watch(&mut self, live: &Live<'_>) {
        let round = self.round;
        let Some(at) = with(|stall| stall.held.as_ref().map(|held| held.cell)).flatten() else {
            return;
        };
        let exit = live[at].as_ref().map(|serving| serving.duty_exit.clone());
        with(|stall| {
            if stall.done.is_some_and(|done| round >= done) {
                return;
            }
            match &exit {
                None => stall.no_tenure += u32::from(stall.gone.is_some()),
                Some(Some(exit)) if stall.exit.is_none() => {
                    stall.exit = Some((round, format!("{exit:?}")));
                }
                Some(_) => {}
            }
        });
    }
}
