//! Each shard's clock accumulates the time between consecutive surveys that read the shard unserved.
//!
//! A failed read leaves the shard's service status unknown, so its clock preserves `counted_us`.

use std::collections::BTreeMap;

use crate::failover::records::Host;
use crate::failover::report::status::{CLEAR_TICKS, serves};
use crate::failover::zone_loop::evidence::ReportMemory;
use crate::failover::zone_loop::observe::{Observation, ShardRecords};
use crate::failover::zone_loop::status::Unserved;
use crate::net::ownership::Shard;

/// A loop pause contributes at most one fresh window to `counted_us`.
#[derive(Debug, Clone, Copy)]
struct Clock {
    counted_us: u64,
    read_us: Option<u64>,
    served: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Clocks(BTreeMap<Shard, Clock>);

impl Clocks {
    pub(super) fn retain(&mut self, listed: impl Fn(Shard) -> bool) {
        self.0.retain(|&shard, _| listed(shard));
    }

    pub(super) fn of(&self, shard: Shard, bound_us: u64) -> Option<Unserved> {
        self.0.get(&shard).map(|clock| Unserved {
            counted_us: clock.counted_us,
            past: clock.served == 0 && clock.counted_us > bound_us,
            judged: clock.read_us.is_some(),
        })
    }

    fn run(&mut self, shard: Shard, fresh_us: u64, now_us: u64) {
        let clock = self.0.entry(shard).or_insert(Clock {
            counted_us: 0,
            read_us: None,
            served: 0,
        });
        let since = clock.read_us.map_or(0, |read| now_us.saturating_sub(read));
        clock.counted_us = clock.counted_us.saturating_add(since.min(fresh_us));
        (clock.read_us, clock.served) = (Some(now_us), 0);
    }

    fn serve(&mut self, shard: Shard) {
        let Some(clock) = self.0.get_mut(&shard) else {
            return;
        };
        (clock.read_us, clock.served) = (None, clock.served + 1);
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
        let judged = view.filter(|view| {
            let reported = view.hosts.iter().any(|held| fresh(held.entry.host));
            !warming && reported
        });
        let Some(view) = judged else {
            self.0.values_mut().for_each(|clock| clock.read_us = None);
            return;
        };
        for held in &view.shards {
            let shard = held.shard;
            let records = held.records.as_ref().ok().and_then(Option::as_ref);
            let owner_read = records.is_some_and(|held| reports.read_at(held.record.owner, now_us));
            let absent = matches!(held.records, Ok(None))
                && (view.census.as_ref()).is_ok_and(|census| !held.unread(census));
            if absent {
                self.0.remove(&shard);
            } else if records.is_some_and(|records| served(records, fresh)) {
                self.serve(shard);
            } else if owner_read {
                self.run(shard, fresh_us, now_us);
            } else if let Some(clock) = self.0.get_mut(&shard) {
                clock.read_us = None;
            }
        }
    }
}

fn served(records: &ShardRecords, fresh: impl Fn(Host) -> bool) -> bool {
    let owner = records.record.owner;
    let mut entries = records.entries.iter().filter(|(host, _)| *host == owner);
    fresh(owner) && entries.any(|(_, entry)| serves(entry))
}
