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
use crate::failover::report::{Health, Phase, held_tenure};
use crate::failover::retire::Target;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::config::OWNER_REPORT_US;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::{HostView, Observation, ShardRecords};
use crate::failover::zone_loop::plan::{refuses, suspects_itself, takes_over};
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

/// Per shard, the current run of surveys on which the evidence of SILENT-STANDBY stands.
pub(crate) type Named = BTreeMap<Shard, Run>;

/// RETURN-ONCE: for each shard, the owner, standby, active volume and enrollment under which an owner's return
/// last started the shard's run anew, with the loop time of that return.
pub(crate) type Returns = BTreeMap<Shard, (Standing, u64)>;

/// The owner, the standby, the active volume and the standby's enrollment that a run stands under.
pub(crate) type Standing = (Host, Host, VolumeId, (u32, Pair));

pub(crate) const UNHEALTHY_REPORTS: u32 = 3;

/// NOMINATION-WAIT: each shard maps to the standby and the record's target whose takeover the unhealthy count
/// waits for, with the loop time of the first survey that waited.
pub(crate) type Taking = BTreeMap<Shard, (Host, Target, u64)>;

pub(crate) type Owed = BTreeMap<Shard, Wait>;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Wait {
    standing: (Target, Host, VolumeId),
    counted_us: u64,
    stood_us: u64,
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
    /// Whether the run's latest survey read the owner lost beside a live standby.
    orphaned: bool,
    since_us: u64,
    stood_us: u64,
}

#[cfg(test)]
thread_local! {
    /// When `OWNER_UNREAD` is true, SILENT-STANDBY treats the owner as live for every verdict.
    pub(crate) static OWNER_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `UNCOUNTED` is true, `refuses(stated, &records.record)` alone determines `yields` in SILENT-STANDBY.
    pub(crate) static UNCOUNTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `UNWAITED` is true, `counts` makes `yields` true even during a takeover.
    pub(crate) static UNWAITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn silent(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> (BTreeSet<Shard>, BTreeSet<Shard>, BTreeSet<Shard>) {
        let (mut silent, mut stalled, mut due) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let bound_us = self.bounds.standby_silent_us();
        self.reports.expire_waits(bound_us);
        let Ok(view) = &observation.zone else {
            return (silent, stalled, due);
        };
        #[cfg(test)]
        let owner_unread = OWNER_UNREAD.get();
        #[cfg(not(test))]
        let owner_unread = false;
        #[cfg(test)]
        let counted = !UNCOUNTED.get();
        #[cfg(not(test))]
        let counted = true;
        #[cfg(test)]
        let waited_for = !UNWAITED.get();
        #[cfg(not(test))]
        let waited_for = true;
        let takeover_us = (self.bounds.fence_us()).saturating_add(self.bounds.silent_us());
        let fresh_us = self.bounds.fresh_us();
        let unlisted = !observation.complete.instances;
        let (due_us, last_us) = (self.bounds.nomination_due_us(), self.survey.last_us);
        let owed = &mut self.survey.owed;
        let runs = &mut self.survey.named;
        let returns = &mut self.survey.returned;
        let listed = |shard: &Shard| {
            (view.shards)
                .binary_search_by_key(shard, |held| held.shard)
                .is_ok()
        };
        runs.retain(|shard, _| listed(shard));
        owed.retain(|shard, _| listed(shard));
        self.survey.taking.retain(|shard, _| listed(shard));
        returns.retain(|shard, _| listed(shard));
        let seen = |host: Host| {
            let at = (view.hosts)
                .binary_search_by_key(&host, |seen| seen.entry.host)
                .ok()?;
            Some(&view.hosts[at])
        };
        let verdict = |host: Host| seen(host).map(|seen| seen.verdict);
        let owner_of = |host: Host, serves: bool| {
            if owner_unread {
                return Some(HostEvidence::Live);
            }
            let seen = seen(host)?;
            let health = seen.report.as_ref().and_then(|report| report.host.health);
            (serves || health != Some(Health::Unhealthy)).then_some(seen.verdict)
        };
        let stands = |verdict: Option<HostEvidence>| match verdict {
            Some(HostEvidence::Live) => true,
            Some(HostEvidence::Unknown) => unlisted,
            _ => false,
        };
        let lost = |host: Host| !owner_unread && verdict(host) == Some(HostEvidence::Lost);
        let live = |host: Host| verdict(host) == Some(HostEvidence::Live);
        let ended = |owner: Host, standby: Host| {
            live(owner) || lost(standby) || seen(standby).is_none_or(suspects_itself)
        };
        for held in &view.shards {
            let Ok(records) = &held.records else {
                let kept = runs.get(&held.shard).is_some_and(|run| {
                    (lost(run.owner) || stands(owner_of(run.owner, false)))
                        && stands(verdict(run.standby))
                });
                if !kept {
                    runs.remove(&held.shard);
                }
                let over = |wait: &Wait| ended(wait.standing.0.owner, wait.standing.1);
                if owed.get(&held.shard).is_some_and(over) {
                    owed.remove(&held.shard);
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
                owed.remove(&held.shard);
                returns.remove(&held.shard);
                self.survey.taking.remove(&held.shard);
                continue;
            };
            let (holder, volume) = (records.record.owner, records.record.active);
            let boot = (self.reports.latest(standby)).map(|report| report.writer.boot);
            let named = (holder, standby, volume, enrolled);
            let waited = self.reports.waited(standby, held.shard, volume);
            let unseen = |since_us: u64| waited.is_none_or(|at_us| at_us < since_us);
            let spent = |(of, since_us): &(Standing, u64)| *of != named || !unseen(*since_us);
            if returns.get(&held.shard).is_some_and(spent) {
                returns.remove(&held.shard);
            }
            let rebooted =
                |run: &Run| run.boot != boot && waited.is_some_and(|at_us| at_us >= run.stood_us);
            let run = run.filter(|run| {
                (run.owner, run.standby, run.volume, run.enrolled) == named && !rebooted(run)
            });
            let standing = (Target::of(&records.record), standby, volume);
            let wait = owed.get(&held.shard).copied();
            let wait = wait.filter(|wait| wait.standing == standing);
            let taken = |view: &HostView| takes_over(&self.bounds, view, records, true);
            let ends = ended(holder, standby) || seen(standby).is_some_and(taken);
            let read = seen(standby).is_some_and(|view| view.answered);
            if !ends && read && live(standby) && lost(holder) {
                let since = |wait: Wait| now_us.saturating_sub(wait.stood_us);
                let adjacent =
                    |wait: &Wait| Some(wait.stood_us) == last_us && since(*wait) <= fresh_us;
                let added_us = wait.filter(adjacent).map_or(0, since);
                let counted_us = wait.map_or(0, |wait| wait.counted_us);
                let counted_us = counted_us.saturating_add(added_us);
                let stood = Wait {
                    standing,
                    counted_us,
                    stood_us: now_us,
                };
                owed.insert(held.shard, stood);
                if counted_us > due_us {
                    due.insert(held.shard);
                }
            } else if ends || wait.is_none() {
                owed.remove(&held.shard);
            }
            let stated = seen(standby).and_then(|seen| seen.report.as_deref());
            let counts = counted && self.reports.unhealthy(standby) >= UNHEALTHY_REPORTS;
            let target = Target::of(&records.record);
            let taken_us = self.reports.taken_us(standby).unwrap_or(0);
            let young = waited.is_some_and(|at_us| taken_us.saturating_sub(at_us) <= bound_us);
            let taking = counts
                && waited_for
                && seen(standby).is_some_and(|seen| takes_over(&self.bounds, seen, records, young));
            let since_us = (self.survey.taking.get(&held.shard))
                .filter(|&&(host, of, _)| (host, of) == (standby, target))
                .map(|&(.., since_us)| since_us)
                .or(taking.then_some(now_us));
            match since_us.filter(|_| counts) {
                Some(since_us) => {
                    let waited = (standby, target, since_us);
                    self.survey.taking.insert(held.shard, waited);
                }
                None => {
                    self.survey.taking.remove(&held.shard);
                }
            }
            let waits =
                taking && since_us.is_some_and(|at_us| now_us.saturating_sub(at_us) <= takeover_us);
            let yields = (counts && !waits) || refuses(stated, &records.record);
            if yields && live(holder) && live(standby) {
                silent.insert(held.shard);
            }
            let owner = owner_of(holder, owner_serves(records));
            let orphaned = lost(holder) && live(standby);
            match (owner, verdict(standby)) {
                (Some(HostEvidence::Live), Some(HostEvidence::Live)) => {}
                _ if orphaned => {}
                (owner, named) if run.is_some() && stands(owner) && stands(named) => {
                    continue;
                }
                _ => {
                    runs.remove(&held.shard);
                    continue;
                }
            }
            let run = run.filter(|run| now_us.saturating_sub(run.stood_us) <= fresh_us);
            // RETURN-ONCE: the owner's return from a lost reading starts the run anew, once for a silence of the
            // standby. A later return with no wait entry of the standby read since the first counts from the
            // first, so an owner that reads lost and live by turns leaves the silence its bound.
            let back = run.is_some_and(|run| run.orphaned && !orphaned);
            let first = (returns.get(&held.shard)).map(|&(_, since_us)| since_us);
            let run = run.filter(|run| orphaned || !run.orphaned);
            let since_us = match run {
                Some(run) => run.since_us,
                None if back => first.unwrap_or(now_us),
                None => now_us,
            };
            if back {
                returns.insert(held.shard, (named, since_us));
            }
            let past = taken_us.saturating_sub(since_us.max(waited.unwrap_or(0))) > bound_us;
            let stood = Run {
                owner: holder,
                standby,
                volume,
                enrolled,
                boot,
                orphaned,
                since_us,
                stood_us: now_us,
            };
            runs.insert(held.shard, stood);
            if past && orphaned {
                stalled.insert(held.shard);
            } else if past {
                silent.insert(held.shard);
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
        (silent, stalled, due)
    }

    pub(super) fn forget_runs(&mut self, host: Host) {
        let names = |run: &Run| run.owner == host || run.standby == host;
        self.survey.named.retain(|_, run| !names(run));
        let stands =
            |((owner, standby, ..), _): &(Standing, u64)| *owner != host && *standby != host;
        self.survey.returned.retain(|_, mark| stands(mark));
    }
}

pub(super) fn owner_serves(records: &ShardRecords) -> bool {
    let (holder, volume) = (records.record.owner, records.record.active);
    let tenure = held_tenure(Target::of(&records.record));
    records.entries.iter().any(|(host, entry)| {
        *host == holder
            && entry.volume == volume
            && entry.phase == Some(Phase::Serving)
            && tenure.is_some()
            && entry.tenure == tenure
            && (entry.report_age_us).is_some_and(|age| age <= OWNER_REPORT_US)
    })
}
