//! The time for which nobody has served each shard, on one clock a shard.
//!
//! - A survey that reads the shard down adds the time since the last survey that read it, whatever that one read, and
//!   at most one fresh window. A shard with no clock starts at zero.
//! - A count of [`CLEAR_TICKS`] ends the clock. A survey that reads the shard down starts the count at zero.

use std::collections::BTreeMap;

use crate::failover::records::Host;
use crate::failover::report::status::{CLEAR_TICKS, serves};
use crate::failover::zone_loop::evidence::{HostEvidence, ReportMemory};
use crate::failover::zone_loop::observe::{HostView, Observation, ShardRecords};
use crate::failover::zone_loop::status::Unserved;
use crate::net::ownership::Shard;

/// `read_us` timestamps the last survey that read the shard. `down` is true if that survey read the shard as down.
/// `served` counts the surveys since the last down reading that read the shard served while the owner's report
/// advanced.
#[derive(Debug, Clone, Copy)]
struct Clock {
    counted_us: u64,
    read_us: u64,
    down: bool,
    served: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Clocks(BTreeMap<Shard, Clock>);

impl Clocks {
    pub(super) fn retain(&mut self, listed: impl Fn(Shard) -> bool) {
        self.0.retain(|&shard, _| listed(shard));
    }

    /// The clock of `shard` behind the survey of `now_us`.
    pub(super) fn of(&self, shard: Shard, bound_us: u64, now_us: u64) -> Option<Unserved> {
        self.0.get(&shard).map(|clock| Unserved {
            counted_us: clock.counted_us,
            past: clock.down && clock.counted_us > bound_us,
            judged: clock.read_us == now_us,
        })
    }

    fn run(&mut self, shard: Shard, fresh_us: u64, now_us: u64) {
        let clock = self.0.entry(shard).or_insert(Clock {
            counted_us: 0,
            read_us: now_us,
            down: true,
            served: 0,
        });
        let since = now_us.saturating_sub(clock.read_us);
        clock.counted_us = clock.counted_us.saturating_add(since.min(fresh_us));
        (clock.read_us, clock.down, clock.served) = (now_us, true, 0);
    }

    /// Records a survey at `now_us` that read `shard` served. `advanced` is true when the shard owner's report
    /// advanced at `now_us`.
    fn serve(&mut self, shard: Shard, now_us: u64, advanced: bool) {
        let Some(clock) = self.0.get_mut(&shard) else {
            return;
        };
        (clock.read_us, clock.down) = (now_us, false);
        clock.served += u64::from(advanced);
        if clock.served >= CLEAR_TICKS {
            self.0.remove(&shard);
        }
    }

    /// `warming` leaves every clock as it stands. `foreign` says that the last conclusive reading of the store table, a
    /// `Some` of [`Observation::records_foreign`], was as another fleet's, or that the run has none yet: the host that
    /// the directory lists under an owner's number can then be another host than the owner, so a survey counts nothing
    /// for it unless the loop holds a report-read stamp for that owner equal to the survey's loop time. Without that
    /// stamp a survey counts for a gone host's shard only where it refused the owner's report, did not also mark the
    /// read as unanswered ([`HostView::answered`]), and the listing shows the instance down: an owner beside impaired
    /// checks can still serve, and a read with no answer shows nothing of the owner.
    pub(super) fn survey(
        &mut self,
        observation: &Observation,
        reports: &ReportMemory,
        (warming, foreign): (bool, bool),
        (fresh_us, now_us): (u64, u64),
    ) {
        let fresh = |host: Host| {
            let silence = reports.silence(host, now_us);
            silence.advanced && silence.silent_us <= fresh_us
        };
        let advanced = |host: Host| {
            let silence = reports.silence(host, now_us);
            silence.advanced && silence.silent_us == 0
        };
        let view = observation.zone.as_ref().ok();
        let Some(view) = view.filter(|_| !warming) else {
            return;
        };
        let reported = view.hosts.iter().any(|held| fresh(held.entry.host));
        let gone = |host: Host| {
            let at = (view.hosts).binary_search_by_key(&host, |held| held.entry.host);
            let held = at.ok().map(|at| &view.hosts[at]);
            let down = |held: &HostView| match reports.read_at(host, now_us) {
                true => held.down,
                false => !foreign && held.answered && held.instance_down,
            };
            !fresh(host)
                && held.is_some_and(|held| held.verdict == HostEvidence::Lost && down(held))
        };
        for held in &view.shards {
            let Some(owner) = held.owner else {
                continue;
            };
            let read = reported && reports.read_at(owner, now_us);
            match &held.records {
                _ if gone(owner) => self.run(held.shard, fresh_us, now_us),
                Ok(Some(records)) if read => match served(records, fresh) {
                    true => self.serve(held.shard, now_us, advanced(owner)),
                    false => self.run(held.shard, fresh_us, now_us),
                },
                _ => {}
            }
        }
    }
}

fn served(records: &ShardRecords, fresh: impl Fn(Host) -> bool) -> bool {
    let owner = records.record.owner;
    let mut entries = records.entries.iter().filter(|(host, _)| *host == owner);
    fresh(owner) && entries.any(|(_, entry)| serves(entry))
}
