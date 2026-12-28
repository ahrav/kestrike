//! [`Journal::beside`] runs at most one [`Pass::step`] per call. `starts` gates new passes; an active pass continues either way.

use super::super::super::owner::Cut;
use super::pass::Pass;
use super::{Journal, Store};
use crate::failover::records::UNIT_ENTRIES;
use crate::host::plan::{Ahead, blocks_let_in, publish_ahead_due};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{CaptureError, Disk, Platform, Storage};

const VIEW_US: u64 = 50_000;

#[derive(Debug, Default)]
pub(super) struct Pace {
    pub(super) due: bool,
    unwritten: bool,
    from: Option<(u64, u64)>,
    spanned: Option<(u64, u64)>,
    rates: [(u64, u64); 2],
    lets: u64,
    began: Option<u64>,
    turns: u64,
    turn_us: u64,
    pass_us: u64,
}

impl Pace {
    fn seen(&mut self, now_us: u64, head: u64) -> [(u64, u64); 3] {
        // A pass takes no reading of the log, so its span and its blocks make both rates, and the turns count anew
        // behind it.
        if let Some((since_us, since_head)) = self.spanned.take() {
            let span_us = now_us.saturating_sub(since_us).max(VIEW_US);
            self.rates = [(head.saturating_sub(since_head), span_us); 2];
        }
        let (mut from_us, from_head) = *self.from.get_or_insert((now_us, head));
        self.turns += 1;
        if head <= from_head {
            (self.from, self.turns, from_us) = (Some((now_us, head)), 0, now_us);
        }
        let spent_us = now_us.saturating_sub(from_us);
        if self.turn_us == 0 {
            self.turn_us = spent_us / self.turns.max(1);
        }
        let running = (
            head.saturating_sub(from_head),
            spent_us.max(VIEW_US.div_ceil(4)),
        );
        if spent_us >= VIEW_US {
            self.rates = [running, self.rates[0]];
            self.from = Some((now_us, head));
            (self.turn_us, self.turns) = (spent_us / self.turns.max(1), 0);
        }
        [running, self.rates[0], self.rates[1]]
    }

    fn begins(&mut self, now: u64) {
        (self.began, self.spanned, self.turns) = (Some(now), self.from.take(), 0);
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
        let clock = || crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC);
        let stepped = clock();
        if self.policy.unit_due(now, 0) && self.presses(volume.storage()) {
            self.policy.press(now);
        }
        volume.price_units(self.policy.unit_price());
        let pass = pass.step(volume, &mut self.store, &mut self.policy, now);
        self.spent(stepped.zip(clock()));
        match pass {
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
        let read = storage.with_suffix(|log| (Ahead::read(log), log.blocks_from(record.cut)));
        let Ok((log, behind)) = read else {
            return Ok(None);
        };
        let current = behind.is_some_and(|blocks| blocks <= self.policy.defer_blocks());
        let seen = self.pace.seen(now / 1_000, log.head);
        let fastest = (seen.iter()).fold((0, 1), |fastest: (u64, u64), window| {
            let faster = u128::from(window.0) * u128::from(fastest.1)
                > u128::from(fastest.0) * u128::from(window.1);
            if faster { *window } else { fastest }
        });
        let members = Self::members(storage) as u64;
        let units = members.div_ceil(UNIT_ENTRIES).saturating_add(1);
        let run = u64::from(self.policy.run_units().min(volume.pass_run()).max(1));
        let paced_us = (units.div_ceil(run) - 1)
            .saturating_mul(run)
            .saturating_mul(self.policy.paced_unit_ns().div_ceil(1_000));
        let shared_us = volume.unit_share_span(units.saturating_mul(2), fastest);
        let walks = (self.policy.n_max() as u64).div_ceil(u64::from(self.policy.walk_slots()));
        // The walk is estimated from the turn's length until a pass has been measured, as in the owner's duties.
        let written_us = paced_us.max(shared_us);
        let pass_us = u128::from(match self.pace.pass_us {
            0 => (walks.saturating_mul(self.pace.turn_us)).saturating_add(written_us),
            measured_us => measured_us.max(written_us),
        });
        self.pace.lets = blocks_let_in(pass_us, seen).saturating_add(self.bounds.margin);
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
                self.pace.begins(now);
                Ok(Some(pass))
            }
            Ok(None) | Err(CaptureError::Unavailable | CaptureError::NoFreeCheckpointSlot) => {
                Ok(None)
            }
            Err(error) => Err(Cut::new(format!("capture-start {error:?}"))),
        }
    }

    fn presses(&self, storage: &Storage<TestPlatform>) -> bool {
        let lets = self.pace.lets.max(self.bounds.margin);
        let left = storage.with_suffix(|log| log.headroom());
        self.policy.unit_price().is_none() && matches!(left, Ok(Some((left, _))) if left <= lets)
    }

    pub(super) fn frees(&self) -> bool {
        #[cfg(test)]
        if self.held {
            return false;
        }
        self.beside.is_some() || (!self.pace.unwritten && self.store.possible.free_slot().is_some())
    }
}

#[cfg(test)]
mod pace_tests {
    use super::{Ahead, Pace, publish_ahead_due};

    /// `Pace` preserves the 1 ms pre-pass `turn_us`, so the 6 s pass sets the projection window. The projected 12 blocks plus the 128-block margin fit within the 300-block headroom.
    #[test]
    fn a_pass_of_six_seconds_behind_two_turns_leaves_the_next_reading_asking_for_no_pass() {
        let mut pace = Pace::default();
        let _ = pace.seen(10_000, 100);
        let _ = pace.seen(11_000, 101);
        assert_eq!(
            pace.turn_us, 1_000,
            "premise: the two turns ahead of the pass lie 1 ms apart"
        );
        pace.begins(11_000_000);
        pace.pass_us = 6_000_000;
        let seen = pace.seen(6_011_000, 112);
        assert_eq!(seen[0].0, 0, "the reading's own window holds no block");
        assert_eq!(
            seen[1..],
            [(12, 6_001_000); 2],
            "the pass's 12 blocks over its span make both rates"
        );
        assert_eq!(
            pace.turn_us, 1_000,
            "a turn reads as long as the turns ahead of the pass"
        );
        let log = Ahead {
            head: 112,
            room: Some((300, 0)),
            turning: Some((50, 0)),
            reach: 10_000,
        };
        let pass_us = u128::from((64 * pace.turn_us).max(pace.pass_us));
        assert!(
            !publish_ahead_due(&log, (true, Some(0)), 128, pass_us, seen),
            "12 blocks and the margin of 128 fit the room of 300, so the reading asks for no pass"
        );
    }
}
