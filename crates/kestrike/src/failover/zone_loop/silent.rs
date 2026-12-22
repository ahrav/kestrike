//! The loop classifies a named standby as silent when its wait-entry deadline expires for the shard and active volume.
//!
//! - SILENT-STANDBY: a host agent seals the entry of a waiting standby process, in phase `Standby`, into each
//!   report while that process's status is fresh (`standing` in `host::recover`, REPORT-PER-PERIOD in
//!   `host::agent`). The loop reads a named standby *silent* where no report of its host that the loop accepted
//!   inside the bound holds that entry for the shard and the record's active volume (WAITS-SEEN in
//!   `zone_loop::evidence`). The rule reads presence: a report with no such entry counts the same whatever left
//!   the entry out.
//! - The evidence stands only on a survey that reads the record's owner and the standby's host live and the
//!   standby's pair enrolled for its live attach of the active volume. Behind an owner's loss the named standby
//!   takes the shard over and its wait entry leaves the reports, and a host that reads unknown, in conflict or
//!   lost is judged by that verdict.
//! - The bound is [`ZoneBounds::standby_silent_us`](crate::failover::zone_loop::config::ZoneBounds::standby_silent_us)
//!   on the loop's clock. It starts at the later of two loop times: the first survey of the current unbroken run
//!   of surveys on which the evidence stands for this standby and this active volume, and the last accepted
//!   report that holds the entry. A survey on which the evidence does not stand ends the run, so the bound starts
//!   again at the next survey on which it does. A host reads live from its second accepted report, so a run
//!   starts behind the loop's first accepted report of the host.
//! - A survey that leaves a shard's records unread keeps the shard's run and adds the shard to no silent set.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::records::{Host, Reach, VolumeId};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::Observation;
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

/// Per shard, the standby and active volume of its current run of surveys on which the evidence of SILENT-STANDBY
/// stands, with the loop time of the run's first survey.
pub(crate) type Named = BTreeMap<Shard, (Host, VolumeId, u64)>;

#[cfg(test)]
thread_local! {
    /// When `OWNER_UNREAD` is true, SILENT-STANDBY treats the owner as live for every verdict.
    pub(crate) static OWNER_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// SILENT-STANDBY: the shards of `observation` whose named standby is silent at `now_us`. The call keeps the
    /// run of each shard it leaves unread, starts or keeps the run of each shard the evidence stands for, and
    /// drops every other run, those of the shards the directory no longer lists among them.
    pub(super) fn silent(&mut self, observation: &Observation, now_us: u64) -> BTreeSet<Shard> {
        let mut silent = BTreeSet::new();
        let Ok(view) = &observation.zone else {
            return silent;
        };
        #[cfg(test)]
        let owner_unread = OWNER_UNREAD.get();
        #[cfg(not(test))]
        let owner_unread = false;
        let bound_us = self.bounds.standby_silent_us();
        let named = &mut self.survey.named;
        let listed = |shard: &Shard| view.shards.iter().any(|held| held.shard == *shard);
        named.retain(|shard, _| listed(shard));
        for held in &view.shards {
            let Ok(records) = &held.records else {
                continue;
            };
            let live = |host: Host| {
                let seen = view.hosts.iter().find(|seen| seen.entry.host == host);
                seen.is_some_and(|seen| seen.verdict == HostEvidence::Live)
            };
            let standing = records.as_ref().and_then(|records| {
                let (record, active) = (&records.record, &records.active);
                let standby = record.standby.filter(|_| record.reach == Reach::Shared)?;
                let enrolled = active.volume == record.active && active.enrolled(standby).is_some();
                let owner = owner_unread || live(record.owner);
                (enrolled && owner && live(standby)).then_some((standby, record.active))
            });
            let Some((standby, volume)) = standing else {
                named.remove(&held.shard);
                continue;
            };
            let kept = named.get(&held.shard).copied();
            let since = match kept.filter(|&(host, active, _)| (host, active) == (standby, volume))
            {
                Some((.., since)) => since,
                None => {
                    named.insert(held.shard, (standby, volume, now_us));
                    now_us
                }
            };
            let waited = self.reports.waited(standby, held.shard, volume);
            let start = since.max(waited.unwrap_or(0));
            if now_us.saturating_sub(start) > bound_us {
                silent.insert(held.shard);
            }
        }
        silent
    }
}
