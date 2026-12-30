//! The time for which nobody has served each shard, on one clock a shard.
//!
//! - A survey that reads the shard down adds the time since the last survey that read it, whatever that one read, and
//!   at most one fresh window. A shard with no clock starts at zero.
//! - [`CLEAR_TICKS`] surveys that read the shard served, with none between them that read it down, end the clock.

use std::collections::BTreeMap;

use crate::failover::records::Host;
use crate::failover::report::status::{CLEAR_TICKS, volume_serves};
use crate::failover::zone_loop::evidence::{HostEvidence, ReportMemory};
use crate::failover::zone_loop::observe::{Observation, ShardRecords};
use crate::failover::zone_loop::status::Unserved;
use crate::net::ownership::Shard;

/// `read_us` is the time of the last survey that read the shard, and `served` counts the surveys that read it served
/// behind the last one that read it down.
#[derive(Debug, Clone, Copy)]
struct Clock {
    counted_us: u64,
    read_us: u64,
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
            past: clock.served == 0 && clock.counted_us > bound_us,
            judged: clock.read_us == now_us,
        })
    }

    fn run(&mut self, shard: Shard, fresh_us: u64, now_us: u64) {
        let clock = self.0.entry(shard).or_insert(Clock {
            counted_us: 0,
            read_us: now_us,
            served: 0,
        });
        let since = now_us.saturating_sub(clock.read_us);
        clock.counted_us = clock.counted_us.saturating_add(since.min(fresh_us));
        (clock.read_us, clock.served) = (now_us, 0);
    }

    fn serve(&mut self, shard: Shard, now_us: u64) {
        let Some(clock) = self.0.get_mut(&shard) else {
            return;
        };
        (clock.read_us, clock.served) = (now_us, clock.served + 1);
        if clock.served >= CLEAR_TICKS {
            self.0.remove(&shard);
        }
    }

    pub(super) fn survey(
        &mut self,
        observation: &Observation,
        reports: &ReportMemory,
        warming: bool,
        (fresh_us, now_us): (u64, u64),
    ) {
        let fresh = |host: Host| {
            let silence = reports.silence(host, now_us);
            silence.advanced && silence.silent_us <= fresh_us
        };
        let view = observation.zone.as_ref().ok();
        let Some(view) = view.filter(|_| !warming) else {
            return;
        };
        let reported = view.hosts.iter().any(|held| fresh(held.entry.host));
        let gone = |host: Host| {
            let mut hosts = view.hosts.iter().filter(|held| held.entry.host == host);
            !fresh(host) && hosts.any(|held| held.verdict == HostEvidence::Lost && held.down)
        };
        for held in &view.shards {
            let Some(owner) = held.owner.filter(|&owner| reports.read_at(owner, now_us)) else {
                continue;
            };
            match &held.records {
                _ if gone(owner) => self.run(held.shard, fresh_us, now_us),
                Ok(Some(records)) if reported => match served(records, fresh) {
                    true => self.serve(held.shard, now_us),
                    false => self.run(held.shard, fresh_us, now_us),
                },
                _ => {}
            }
        }
    }
}

pub(super) fn served(records: &ShardRecords, fresh: impl Fn(Host) -> bool) -> bool {
    let owner = records.record.owner;
    let mut entries = records.entries.iter().filter(|(host, _)| *host == owner);
    let second = records.follower.as_deref();
    fresh(owner) && entries.any(|(_, entry)| volume_serves(&records.record, entry, second))
}
