//! The loop reads which standby attachments a host's attachment gauge already counts.
//!
//! - GAUGE-COUNTS: HEADROOM (`failover::standbys`) owes a host one attachment for each census entry that names
//!   it, and the host's gauge counts an attachment once its volume is attached. An entry whose attachment the
//!   gauge counts is credited, so the attachment is owed once. The loop reads the gauge as counting a host's
//!   attach of a shard's active volume where the volume record shows that attach live with its pair enrolled and
//!   the loop took the host's held report at least
//!   [`ZoneBounds::gauge_settle_us`](crate::failover::zone_loop::config::ZoneBounds::gauge_settle_us) behind the
//!   first survey of the current run that read the attach so. A host enrolls its pair for an attach it holds, so
//!   the enrollment follows the attachment, and a gauge sampled behind the loop's first reading of the
//!   enrollment counts it. A report the loop took earlier can carry a gauge sampled ahead of the attachment, and
//!   crediting it would admit one attachment more than the host's limit.
//! - A survey that leaves a shard's records unread keeps the shard's readings and credits none of them. A survey
//!   that reads the shard keeps the reading of each attach it still reads live and enrolled and drops the rest.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::records::{Host, VolumeId};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::observe::Observation;
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

/// Per shard and host, the volume and entry of the host's enrolled attach of the shard's active volume and the
/// loop time of the first survey of the current run that read it.
pub(crate) type Enrolled = BTreeMap<(Shard, Host), (VolumeId, u32, u64)>;

#[cfg(test)]
thread_local! {
    /// When `GAUGE_UNORDERED` is true, GAUGE-COUNTS credits an enrolled attach whenever
    /// `self.reports.taken_us(host)` returns `Some`, regardless of the timestamp.
    pub(crate) static GAUGE_UNORDERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// GAUGE-COUNTS: the shards and hosts whose attach of the shard's active volume the host's held report counts
    /// in its attachment gauge, at `now_us`.
    pub(super) fn counted(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(Shard, Host)> {
        let mut counted = BTreeSet::new();
        let Ok(view) = &observation.zone else {
            return counted;
        };
        let settle_us = self.bounds.gauge_settle_us();
        #[cfg(test)]
        let unordered = GAUGE_UNORDERED.get();
        #[cfg(not(test))]
        let unordered = false;
        let mut kept = Enrolled::new();
        for held in &view.shards {
            let Ok(Some(records)) = &held.records else {
                let (first, last) = (Host::new(1), Host::new(u64::MAX));
                let unread = first.zip(last).map(|(first, last)| {
                    (self.survey.enrolled).range((held.shard, first)..=(held.shard, last))
                });
                kept.extend(
                    unread
                        .into_iter()
                        .flatten()
                        .map(|(key, read)| (*key, *read)),
                );
                continue;
            };
            let (record, active) = (&records.record, &records.active);
            let attached = active
                .live_hosts()
                .filter(|_| active.volume == record.active);
            for host in attached.filter(|&host| host != record.owner) {
                let Some(seq) = active
                    .live(host)
                    .filter(|_| active.enrolled(host).is_some())
                else {
                    continue;
                };
                let key = (held.shard, host);
                let read = (self.survey.enrolled.get(&key).copied())
                    .filter(|&(volume, entry, _)| (volume, entry) == (active.volume, seq));
                let (.., since) =
                    *kept
                        .entry(key)
                        .or_insert(read.unwrap_or((active.volume, seq, now_us)));
                let taken = self.reports.taken_us(host);
                let behind = |taken: u64| unordered || taken >= since.saturating_add(settle_us);
                if taken.is_some_and(behind) {
                    counted.insert(key);
                }
            }
        }
        self.survey.enrolled = kept;
        counted
    }
}
