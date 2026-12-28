//! [`Journal::beside`] runs at most one [`Pass::step`] per call. `starts` gates new passes; an active pass continues either way.

use super::super::super::owner::Cut;
use super::pass::Pass;
use super::{Journal, Store};
use crate::failover::records::UNIT_ENTRIES;
use crate::host::plan::{Ahead, publish_ahead_due};
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{CaptureError, Disk, Platform};

const VIEW_US: u64 = 50_000;

#[derive(Debug, Default)]
pub(super) struct Pace {
    pub(super) due: bool,
    unwritten: bool,
    from: Option<(u64, u64)>,
    paid: Option<u64>,
    came: u64,
    rates: [(u64, u64, u64); 2],
    began: Option<u64>,
    turns: u64,
    turn_us: u64,
    pass_us: u64,
}

impl Pace {
    fn seen(&mut self, now_us: u64, (head, paid): (u64, u64)) -> [(u64, u64, u64); 3] {
        let (from_us, from_head) = *self.from.get_or_insert((now_us, head));
        let last = self.paid.replace(paid).unwrap_or(paid);
        self.came = self.came.saturating_add(paid.saturating_sub(last));
        let spent_us = now_us.saturating_sub(from_us);
        self.turns += 1;
        if self.turn_us == 0 {
            self.turn_us = spent_us / self.turns;
        }
        let running = (
            head.saturating_sub(from_head),
            self.came,
            spent_us.max(VIEW_US),
        );
        if spent_us >= VIEW_US {
            self.rates = [running, self.rates[0]];
            (self.came, self.from) = (0, Some((now_us, head)));
            (self.turn_us, self.turns) = (spent_us / self.turns.max(1), 0);
        }
        [running, self.rates[0], self.rates[1]]
    }

    pub(super) fn published(&mut self) {
        (self.due, self.unwritten) = (false, false);
    }

    pub(super) fn unwritten(&mut self) {
        self.unwritten = true;
    }
}

impl Journal {
    pub(crate) fn beside<D: Disk>(
        &mut self,
        volume: &mut RigVolume<'_, '_, D>,
        starts: bool,
    ) -> Result<(), Cut> {
        if self.beside.is_none() && !starts {
            return Ok(());
        }
        let ticks = Platform::now_ticks(&volume.storage().platform);
        let now = ticks.ok_or_else(|| Cut::new("clock"))?;
        let pass = match self.beside.take() {
            Some(pass) => pass,
            None => match self.started(volume, now)? {
                Some(pass) => pass,
                None => return Ok(()),
            },
        };
        match pass.step(volume, &mut self.store, &mut self.policy, now) {
            Pass::Done(ended) => {
                let began = self.pace.began.take();
                let spent = began.map_or(0, |began| now.saturating_sub(began));
                self.pace.pass_us = spent / 1_000;
                self.counts.pass_ns = self.counts.pass_ns.saturating_add(spent);
                self.ended(&ended);
            }
            pass => self.beside = Some(pass),
        }
        Ok(())
    }

    fn started<D: Disk>(
        &mut self,
        volume: &RigVolume<'_, '_, D>,
        now: u64,
    ) -> Result<Option<Pass>, Cut> {
        #[cfg(test)]
        if self.held {
            return Ok(None);
        }
        let storage = volume.storage();
        let record = *self.record();
        let own = (record.checkpoint).is_some_and(|named| named.session == volume.session());
        let cut = own.then_some(record.cut);
        let read =
            storage.with_suffix(|log| (log.paid(), Ahead::read(log), log.empty_from(record.cut)));
        let Ok((paid, log, current)) = read else {
            return Ok(None);
        };
        let seen = self.pace.seen(now / 1_000, (log.head, paid));
        let members = Self::members(storage) as u64;
        let units = members.div_ceil(UNIT_ENTRIES).saturating_add(1);
        let paced_us = units.saturating_mul(self.policy.paced_unit_ns().div_ceil(1_000));
        let shared_us = volume.unit_share_span(units.saturating_mul(2));
        let walks = (self.policy.n_max() as u64).div_ceil(u64::from(self.policy.walk_slots()));
        let asked_us = walks
            .saturating_mul(self.pace.turn_us)
            .saturating_add(paced_us.max(shared_us));
        let pass_us = u128::from(asked_us.max(self.pace.pass_us));
        let Store { possible, .. } = &self.store;
        let record = (true, cut);
        let ahead = possible.spare_slot()
            && publish_ahead_due(&log, record, self.bounds.margin, pass_us, seen);
        let asked = self.pace.due || ahead;
        let ceiling = self.policy.due(now, false, false);
        if ceiling && current && !asked {
            self.policy.unchanged(now);
        }
        if !(asked || (ceiling && !current)) || possible.free_slot().is_none() {
            return Ok(None);
        }
        self.policy.changed_bytes(u64::MAX);
        match Pass::start(storage, &self.store, &mut self.policy, (now, false)) {
            Ok(Some(pass)) => {
                self.counts.passes += 1;
                self.pace.began = Some(now);
                Ok(Some(pass))
            }
            Ok(None) | Err(CaptureError::Unavailable | CaptureError::NoFreeCheckpointSlot) => {
                Ok(None)
            }
            Err(error) => Err(Cut::new(format!("capture-start {error:?}"))),
        }
    }

    pub(super) fn frees(&self) -> bool {
        #[cfg(test)]
        if self.held {
            return false;
        }
        self.beside.is_some() || (!self.pace.unwritten && self.store.possible.free_slot().is_some())
    }
}
