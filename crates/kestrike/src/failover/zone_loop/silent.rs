//! The loop classifies a named standby as silent when its wait-entry deadline expires for the shard and active volume.
//!
//! - SILENT-STANDBY: a host agent seals the entry of a waiting standby process, in phase `Standby`, into each
//!   report while that process's status is fresh (`standing` in `host::recover`, `Agent::seal` in
//!   `host::agent`). The loop reads a named standby *silent* where no report of its host that the loop accepted
//!   inside the bound holds that entry for the shard and the record's active volume (WAITS-SEEN in
//!   `zone_loop::evidence`). The rule reads presence: a report with no such entry counts the same whatever left
//!   the entry out.
//! - The evidence stands only on a survey that reads the record's owner and the standby's host live and the
//!   standby's pair enrolled for its live attach of the active volume. Behind an owner's loss the named standby
//!   takes the shard over and its wait entry leaves the reports, and a host that reads unknown, in conflict or
//!   lost is judged by that verdict.
//! - A shard's run ([`Run`]) holds the surveys on which the evidence stands for one standby and one active
//!   volume.
//!   A survey that reads either host unknown beside a whole listing, lost or in conflict, or the record with
//!   another standby, volume or enrollment, ends the run, and a survey more than the fresh window behind the
//!   run's latest starts a new one.
//! - The bound is [`ZoneBounds::standby_silent_us`](crate::failover::zone_loop::config::ZoneBounds::standby_silent_us)
//!   on the loop's clock. It starts at the later of two loop times: the run's first survey, and the last
//!   accepted report that holds the entry. The last report of the standby's host that the loop accepted crosses
//!   it, so a survey that accepts none keeps the shard's reading. A host reads live from its second accepted
//!   report, so a new loop's run starts one report behind its first accepted report of the host.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::evidence::Pair;
use crate::failover::records::{Host, Reach, VolumeId};
use crate::failover::report::Health;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::evidence::{HostEvidence, waits_on};
use crate::failover::zone_loop::observe::{HostView, Observation};
use crate::failover::zone_loop::plan::refuses;
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

/// Per shard, the current run of surveys on which the evidence of SILENT-STANDBY stands.
pub(crate) type Named = BTreeMap<Shard, Run>;

pub(crate) const UNHEALTHY_REPORTS: u32 = 3;

/// For each shard, `Slots` stores the census slot host, active volume, and loop time at the start of the
/// SLOT-WAITS run.
pub(crate) type Slots = BTreeMap<Shard, (Host, VolumeId, u64)>;

fn owner_verdict(view: &HostView) -> Option<HostEvidence> {
    let health = view.report.as_ref().and_then(|report| report.host.health);
    (health != Some(Health::Unhealthy)).then_some(view.verdict)
}

/// A shard starts a new run when its standby, active volume, standby's live attach sequence number, or enrolled
/// `Pair` changes. When a survey leaves the shard's records unread, `silent` judges `owner` and `standby` by that
/// survey's verdicts to decide whether to keep the run. `since_us` and `stood_us` are the loop times of the run's
/// first survey and of its latest.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    owner: Host,
    standby: Host,
    volume: VolumeId,
    enrolled: (u32, Pair),
    boot: Option<[u8; 16]>,
    since_us: u64,
    stood_us: u64,
}

#[cfg(test)]
thread_local! {
    /// When `OWNER_UNREAD` is true, SILENT-STANDBY treats the owner as live for every verdict.
    pub(crate) static OWNER_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn silent(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(Shard, Host)> {
        let mut silent = BTreeSet::new();
        let bound_us = self.bounds.standby_silent_us();
        self.reports.expire_waits(bound_us);
        let Ok(view) = &observation.zone else {
            return silent;
        };
        #[cfg(test)]
        let owner_unread = OWNER_UNREAD.get();
        #[cfg(not(test))]
        let owner_unread = false;
        let fresh_us = self.bounds.fresh_us();
        let reports = &self.reports;
        let unlisted = !observation.complete.instances;
        let unjudged = |host: Host| {
            let silence = reports.silence(host, now_us);
            unlisted && silence.advanced && silence.silent_us <= fresh_us
        };
        let runs = &mut self.survey.named;
        let listed = |shard: &Shard| {
            (view.shards)
                .binary_search_by_key(shard, |held| held.shard)
                .is_ok()
        };
        runs.retain(|shard, _| listed(shard));
        let seen = |host: Host| {
            let at = (view.hosts)
                .binary_search_by_key(&host, |seen| seen.entry.host)
                .ok()?;
            Some(&view.hosts[at])
        };
        let verdict = |host: Host| seen(host).map(|seen| seen.verdict);
        let owner_of = |host: Host| {
            if owner_unread {
                return Some(HostEvidence::Live);
            }
            owner_verdict(seen(host)?)
        };
        let stands = |(verdict, host): (Option<HostEvidence>, Host)| match verdict {
            Some(HostEvidence::Live) => true,
            Some(HostEvidence::Unknown) => unjudged(host),
            _ => false,
        };
        for held in &view.shards {
            let Ok(records) = &held.records else {
                let kept = runs.get(&held.shard).is_some_and(|run| {
                    stands((owner_of(run.owner), run.owner))
                        && stands((verdict(run.standby), run.standby))
                });
                if !kept {
                    runs.remove(&held.shard);
                }
                continue;
            };
            let named = records.as_ref().and_then(|records| {
                let (record, active) = (&records.record, &records.active);
                let standby = record.standby.filter(|_| record.reach == Reach::Shared)?;
                let attach = active.live(standby)?;
                let enrolled = (attach, active.pinned(standby, attach)?);
                let enrolled = (active.volume == record.active).then_some(enrolled)?;
                Some((records, standby, enrolled))
            });
            let run = runs.get(&held.shard).copied();
            let Some((records, standby, enrolled)) = named else {
                runs.remove(&held.shard);
                continue;
            };
            let (holder, volume) = (records.record.owner, records.record.active);
            let boot = (self.reports.latest(standby)).map(|report| report.writer.boot);
            let named = (holder, standby, volume, enrolled);
            let waited = self.reports.waited(standby, held.shard, volume);
            let rebooted =
                |run: &Run| run.boot != boot && waited.is_some_and(|at_us| at_us >= run.stood_us);
            let run = run.filter(|run| {
                (run.owner, run.standby, run.volume, run.enrolled) == named && !rebooted(run)
            });
            let live = |host: Host| verdict(host) == Some(HostEvidence::Live);
            let stated = seen(standby).and_then(|seen| seen.report.as_deref());
            let yields = self.reports.unhealthy(standby) >= UNHEALTHY_REPORTS
                || refuses(stated, &records.record);
            if yields && live(holder) && live(standby) {
                silent.insert((held.shard, standby));
            }
            let owner = owner_of(holder);
            match (owner, verdict(standby)) {
                (Some(HostEvidence::Live), Some(HostEvidence::Live)) => {}
                (owner, named)
                    if run.is_some() && stands((owner, holder)) && stands((named, standby)) =>
                {
                    continue;
                }
                _ => {
                    runs.remove(&held.shard);
                    continue;
                }
            }
            let run = run.filter(|run| now_us.saturating_sub(run.stood_us) <= fresh_us);
            let since_us = run.map_or(now_us, |run| run.since_us);
            let taken_us = self.reports.taken_us(standby).unwrap_or(0);
            let past = taken_us.saturating_sub(since_us.max(waited.unwrap_or(0))) > bound_us;
            let stood = Run {
                owner: holder,
                standby,
                volume,
                enrolled,
                boot,
                since_us,
                stood_us: now_us,
            };
            runs.insert(held.shard, stood);
            if past {
                silent.insert((held.shard, standby));
            }
        }
        let named = |host: Host, shard: Shard, volume: VolumeId| {
            let at = (view.shards).binary_search_by_key(&shard, |held| held.shard);
            at.is_ok_and(|at| match &view.shards[at].records {
                Ok(Some(held)) => (held.record.standby, held.record.active) == (Some(host), volume),
                Ok(None) => false,
                Err(_) => true,
            })
        };
        self.reports.retain_waits(named);
        silent
    }

    pub(super) fn unwaited(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(Shard, Host)> {
        let mut unwaited = BTreeSet::new();
        let bound_us = self.bounds.standby_silent_us();
        let Ok(view) = &observation.zone else {
            return unwaited;
        };
        if !observation.complete.instances {
            return unwaited;
        }
        let slots = &mut self.survey.slots;
        let listed = |shard: &Shard| {
            (view.shards)
                .binary_search_by_key(shard, |held| held.shard)
                .is_ok()
        };
        slots.retain(|shard, _| listed(shard));
        let census = view.census.as_ref().ok();
        let seen = |host: Host| {
            let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
            at.ok().map(|at| &view.hosts[at])
        };
        let live = |host: Host| seen(host).is_some_and(|seen| seen.verdict == HostEvidence::Live);
        let serves = |host: Host| seen(host).and_then(owner_verdict) == Some(HostEvidence::Live);
        let reports = &self.reports;
        let waits = |host: Host, shard: Shard, volume: VolumeId| {
            let taken_us = reports.taken_us(host);
            taken_us.is_some() && reports.waited(host, shard, volume) == taken_us
        };
        for held in &view.shards {
            let Ok(records) = &held.records else {
                continue;
            };
            let slot = records.as_ref().and_then(|records| {
                let (record, active) = (&records.record, &records.active);
                let slot = census?.slot(record.shard)?;
                let named = record.standby.filter(|&named| named != slot.host)?;
                let enrolled =
                    active.volume == record.active && active.enrolled(slot.host).is_some();
                let judged = serves(record.owner) || waits(named, record.shard, record.active);
                (enrolled && slot.host != record.owner && judged && live(named) && live(slot.host))
                    .then_some((slot.host, record.active))
            });
            let Some((host, volume)) = slot else {
                slots.remove(&held.shard);
                continue;
            };
            let report = seen(host).and_then(|seen| seen.report.as_ref());
            let waiting = waits_on(report, held.shard, volume);
            let run = slots
                .get(&held.shard)
                .filter(|run| (run.0, run.1) == (host, volume));
            let since_us = run.filter(|_| !waiting).map_or(now_us, |run| run.2);
            slots.insert(held.shard, (host, volume, since_us));
            let taken_us = reports.taken_us(host).unwrap_or(0);
            if taken_us.saturating_sub(since_us) > bound_us {
                unwaited.insert((held.shard, host));
            }
        }
        unwaited
    }

    pub(super) fn forget_runs(&mut self, host: Host) {
        let names = |run: &Run| run.owner == host || run.standby == host;
        self.survey.named.retain(|_, run| !names(run));
    }
}
